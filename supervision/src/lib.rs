// SPDX-License-Identifier: GPL-3.0-or-later

//! Userspace reference for one local agent and one approved reply destination (RFC-0009).
//!
//! The trusted service owns the supervisor, supplies current monotonic ticks and authenticates
//! operator commands and storage outcomes independently of the model. The isolated agent can
//! suggest reply text only. Its channel must bind each suggestion to the original request.
//!
//! Serialise STOP with each operation, including the actual input handover and the submission
//! to storage. Never queue an authorisation for later use. Run inference and wait for durable
//! storage outside this critical section. STOP cannot recall an effect already performed.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use core::fmt;

use text::{Assembly, Message};

pub mod text;

/// Limits on one session, also used for inspecting the remaining allowance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grant {
    /// First tick at which the grant is invalid.
    pub expires_at: u64,
    /// Number of inputs that may still be admitted.
    pub turns: u32,
    /// Combined byte allowance for inputs and replies.
    pub bytes: usize,
}

/// Correlates a request, its sole staged reply and its storage outcome.
/// A ticket by itself grants no authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    instance: u64,
    sequence: u64,
}

/// Outcome from the trusted storage service for the supplied ticket.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Storage {
    /// Storage has confirmed durability of this exact turn.
    Durable,
    /// Storage failed or durability is uncertain.
    Failed,
}

/// One trusted, fixed local destination. The agent cannot select the sink.
pub trait Sink {
    /// Deliver the whole message as inert text or return false without delivering anything.
    /// This call runs under the STOP serialisation boundary. Never wait, retry or defer it.
    fn try_deliver(&mut self, ticket: Ticket, reply: &Message) -> bool;
}

/// Reasons to refuse an operation, without including any private content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// No session is authorised.
    Stopped,
    /// The deadline has been reached.
    Expired,
    /// A session or turn is already in progress.
    Busy,
    /// The turn or byte allowance is insufficient.
    Budget,
    /// The supervisor has issued its last unique ticket.
    Exhausted,
    /// The ticket does not match the outstanding turn at the required stage.
    Stale,
    /// Durability was not confirmed.
    Storage,
    /// The sink refused the delivery.
    Delivery,
    /// Invalid data frame, line encoding, offset, declared size or padding.
    Malformed,
}

struct Pending {
    ticket: Ticket,
    reply: Reply,
}

enum Reply {
    Sending { input: Message, next: usize },
    Empty,
    Partial(Assembly),
    Ready(Message),
}

struct Session {
    grant: Grant,
    pending: Option<Pending>,
}

/// The service keeps this object outside any agent snapshot.
pub struct Supervisor<S> {
    sink: S,
    last: Ticket,
    session: Option<Session>,
}

impl<S> fmt::Debug for Supervisor<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Both the pending reply and the destination may contain private data.
        f.debug_struct("Supervisor").finish_non_exhaustive()
    }
}

impl<S: Sink> Supervisor<S> {
    /// Construct a stopped supervisor. The trusted caller must choose a fresh instance
    /// identifier across supervisors, including after a service restart or rollback.
    #[must_use]
    pub const fn new(instance: u64, sink: S) -> Self {
        Self {
            sink,
            last: Ticket {
                instance,
                sequence: 0,
            },
            session: None,
        }
    }

    /// Start a fresh session on explicit operator authority.
    ///
    /// # Errors
    ///
    /// Refuses to overwrite a session or accept an expired or unusable allowance.
    pub const fn start(&mut self, now: u64, grant: Grant) -> Result<(), Error> {
        if self.session.is_some() {
            return Err(Error::Busy);
        }
        if now >= grant.expires_at {
            return Err(Error::Expired);
        }
        // Each turn needs at least one byte in each direction.
        if grant.turns == 0 || grant.bytes < 2 {
            return Err(Error::Budget);
        }
        self.session = Some(Session {
            grant,
            pending: None,
        });
        Ok(())
    }

    /// Revoke the session, discarding any outstanding turn. Repeated STOP is harmless.
    pub const fn stop(&mut self) {
        self.session = None;
    }

    /// Invalidate authority before restoring any agent data. Keep the ticket counter.
    pub const fn restore(&mut self) {
        self.stop();
    }

    fn active(&mut self, now: u64) -> Result<&mut Session, Error> {
        if self
            .session
            .as_ref()
            .is_some_and(|s| now >= s.grant.expires_at)
        {
            self.stop();
            return Err(Error::Expired);
        }
        self.session.as_mut().ok_or(Error::Stopped)
    }

    /// Inspect live limits without exposing the pending reply.
    ///
    /// # Errors
    ///
    /// Reports a stopped or expired session.
    pub fn remaining(&mut self, now: u64) -> Result<Grant, Error> {
        Ok(self.active(now)?.grant)
    }

    /// Charge one turn and its input at synchronous handover to the isolated local agent.
    /// The caller must complete the handover before allowing STOP to proceed.
    ///
    /// # Errors
    ///
    /// Requires a live session, no pending turn, a fresh ticket and budget for both the
    /// input and at least one byte of reply. A refusal spends no allowance.
    pub fn admit(&mut self, now: u64, input: &Message) -> Result<Ticket, Error> {
        self.begin(now, input.as_str().len(), Reply::Empty)
    }

    /// Reserve a bounded input for one or more empty data calls. The
    /// supervisor owns the immutable input until the final fetch.
    ///
    /// # Errors
    ///
    /// Same checks and charges as [`Self::admit`]. No additional turn can
    /// start while this one is in progress.
    pub fn queue_input(&mut self, now: u64, input: Message) -> Result<Ticket, Error> {
        self.begin(now, input.as_str().len(), Reply::Sending { input, next: 0 })
    }

    fn begin(&mut self, now: u64, size: usize, reply: Reply) -> Result<Ticket, Error> {
        let last = self.last;
        let session = self.active(now)?;
        if session.pending.is_some() {
            return Err(Error::Busy);
        }
        if session.grant.turns == 0 || session.grant.bytes <= size {
            return Err(Error::Budget);
        }
        let ticket = Ticket {
            instance: last.instance,
            sequence: last.sequence.checked_add(1).ok_or(Error::Exhausted)?,
        };
        session.grant.turns -= 1;
        session.grant.bytes -= size;
        session.pending = Some(Pending { ticket, reply });
        self.last = ticket;
        Ok(ticket)
    }

    /// Hand over exactly the next input frame in response to an empty
    /// data call. Complete the handover before allowing STOP to proceed.
    ///
    /// # Errors
    ///
    /// No data is available after expiry, cancellation, the last frame
    /// or for any other ticket.
    pub fn fetch(&mut self, now: u64, ticket: Ticket) -> Result<[u64; 4], Error> {
        let pending = self
            .active(now)?
            .pending
            .as_mut()
            .filter(|p| p.ticket == ticket)
            .ok_or(Error::Stale)?;
        let Reply::Sending { input, next } = &mut pending.reply else {
            return Err(Error::Stale);
        };
        let (last, frame) = {
            let mut frames = input.frames();
            (
                *next + 1 == frames.len(),
                frames.nth(*next).ok_or(Error::Stale)?,
            )
        };
        if last {
            pending.reply = Reply::Empty;
        } else {
            *next += 1;
        }
        Ok(frame)
    }

    /// Freeze a reply and return the exact text to submit to trusted storage.
    ///
    /// The trusted service pairs this borrow with the original ticket. It
    /// must never reconstruct a reply from mutable agent memory later.
    ///
    /// # Errors
    ///
    /// Requires a live, matching turn awaiting its first reply. An over-budget reply closes
    /// that turn without refunding the input.
    pub fn stage(&mut self, now: u64, ticket: Ticket, reply: Message) -> Result<&Message, Error> {
        let session = self.active(now)?;
        session
            .pending
            .as_ref()
            .filter(|p| p.ticket == ticket && matches!(p.reply, Reply::Empty))
            .ok_or(Error::Stale)?;
        let Some(bytes) = session.grant.bytes.checked_sub(reply.as_str().len()) else {
            session.pending = None;
            return Err(Error::Budget);
        };
        let pending = session.pending.as_mut().ok_or(Error::Stale)?;
        session.grant.bytes = bytes;
        pending.reply = Reply::Ready(reply);
        pending.staged()
    }

    /// Accept one register frame after the kernel's data-only delivery checks.
    ///
    /// The ticket comes from the trusted request binding, never the frame.
    /// Only a complete, validated line is returned for submission to storage.
    /// Reserve its full byte cost once on the first frame. The grant's expiry
    /// bounds the whole exchange and cannot be extended by a fragment.
    ///
    /// # Errors
    ///
    /// A malformed or over-budget frame cancels that turn. A stale ticket
    /// cannot interfere with a different outstanding turn.
    pub fn fragment(
        &mut self,
        now: u64,
        ticket: Ticket,
        tag: u64,
        words: [u64; 4],
    ) -> Result<Option<&Message>, Error> {
        let session = self.active(now)?;
        let pending = session
            .pending
            .as_mut()
            .filter(|p| p.ticket == ticket)
            .ok_or(Error::Stale)?;
        if matches!(pending.reply, Reply::Empty) {
            pending.reply = Reply::Partial(Assembly::new());
        }
        let Reply::Partial(assembly) = &mut pending.reply else {
            return Err(Error::Stale);
        };
        match assembly.push(tag, words, &mut session.grant.bytes) {
            Ok(None) => return Ok(None),
            Ok(Some(message)) => pending.reply = Reply::Ready(message),
            Err(error) => {
                session.pending = None;
                return Err(error);
            }
        }
        session
            .pending
            .as_ref()
            .ok_or(Error::Stale)?
            .staged()
            .map(Some)
    }

    /// Accept only a trusted storage outcome. Recheck authority at the point of delivery.
    ///
    /// # Errors
    ///
    /// Requires a live session and the exact staged ticket. A storage or delivery failure
    /// consumes the turn and its allowance. Uncertain storage also ends
    /// the session, requiring explicit recovery before further admission.
    pub fn finish(&mut self, now: u64, ticket: Ticket, outcome: Storage) -> Result<(), Error> {
        let session = self.active(now)?;
        let Some(Pending {
            reply: Reply::Ready(reply),
            ..
        }) = session
            .pending
            .take_if(|p| p.ticket == ticket && matches!(p.reply, Reply::Ready(_)))
        else {
            return Err(Error::Stale);
        };
        if outcome != Storage::Durable {
            self.stop();
            return Err(Error::Storage);
        }
        if !self.sink.try_deliver(ticket, &reply) {
            return Err(Error::Delivery);
        }
        Ok(())
    }
}

impl Pending {
    const fn staged(&self) -> Result<&Message, Error> {
        if let Reply::Ready(reply) = &self.reply {
            Ok(reply)
        } else {
            Err(Error::Stale)
        }
    }
}

#[cfg(test)]
mod tests;
