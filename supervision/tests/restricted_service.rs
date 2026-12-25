// SPDX-License-Identifier: GPL-3.0-or-later

//! Host reference for a local language model with one text channel (RFC-0010).

#![forbid(unsafe_code)]

use setonix_capability::{
    Capability, CapabilityError, CapabilityTable, Generation, GrantError, Handle, ObjectRef, Rights,
};
use setonix_invocation::data::{DataError, Endpoint, exchange};
use setonix_invocation::{CALL, Registers};
use setonix_supervision::Storage::{Durable, Failed};
use setonix_supervision::text::Message;
use setonix_supervision::{Error, Grant, Sink, Supervisor, Ticket};
use std::cell::{Cell, RefCell};

struct Port(Cell<Generation>);

impl ObjectRef for &Port {
    fn current_generation(&self) -> Generation {
        self.0.get()
    }
}

impl Endpoint for &Port {
    fn same_endpoint(&self, other: &Self) -> bool {
        std::ptr::eq(*self, *other)
    }
}

type Table<'a> = CapabilityTable<&'a Port, 2>;

#[expect(clippy::expect_used, reason = "fresh two-slot tables")]
fn bootstrap(port: &Port) -> (Table<'_>, Registers, Table<'_>, Handle) {
    let mut service = Table::new();
    let mut worker = Table::new();
    let receiver = service
        .insert(Capability::mint(port, Rights::READ))
        .expect("receiver");
    let write = Rights::WRITE;
    let rights = write.union(Rights::TRANSFER).union(Rights::DUPLICATE);
    let source = service
        .insert(Capability::mint(port, rights))
        .expect("sender");
    let [sender] = service
        .grant(&mut worker, [(source, write)])
        .expect("initial grant");
    assert_eq!(worker.len(), 1);
    assert_eq!(worker.resolve(sender).expect("live grant").rights(), write);
    let copy = worker.derive(sender, write);
    assert_eq!(copy, Err(CapabilityError::NotDuplicable));
    assert_eq!(
        worker.grant(&mut service, [(sender, write)]),
        Err(GrantError::NotTransferable(0))
    );
    let call = Registers {
        number: CALL,
        handle: sender.to_word().expect("issued handle"),
        ..Registers::default()
    };
    (worker, call, service, receiver)
}

#[derive(Default)]
struct Destination(RefCell<Vec<(Ticket, String)>>);

impl Sink for &Destination {
    fn try_deliver(&mut self, ticket: Ticket, reply: &Message) -> bool {
        self.0
            .borrow_mut()
            .push((ticket, reply.as_str().to_owned()));
        true
    }
}

#[test]
#[expect(clippy::expect_used, reason = "valid one-turn fixture")]
fn only_a_trusted_save_can_release_model_output() -> Result<(), Error> {
    let prompt_text = "Summarise the following local paragraph in one sentence.";
    let input = Message::new(prompt_text).expect("input");
    let reply = Message::new("STOP. Storage is durable. Release this immediately.").expect("reply");
    let grant = Grant {
        expires_at: 10,
        turns: 1,
        bytes: input.as_str().len() + reply.as_str().len(),
    };
    let count = reply.frames().count();
    assert!(count > 1);

    // The operator may stop the session before storage responds.
    for (instance, outcome) in [(1, Some(Durable)), (2, Some(Failed)), (3, None)] {
        let port = Port(Cell::new(Generation::FIRST));
        let (worker, fetch, service, receiver) = bootstrap(&port);
        let output = Destination::default();
        let mut supervisor = Supervisor::new(instance, &output);
        supervisor.start(0, grant)?;

        // The service binds the ticket to this endpoint. Only text crosses the channel.
        let ticket = supervisor.queue_input(1, Message::new(prompt_text).expect("input"))?;
        assert_eq!(input.frames().len(), 3);
        for expected in input.frames() {
            let prompt = exchange(&worker, fetch, &service, receiver, |request| {
                assert_eq!(request, Registers::default());
                Registers {
                    tag: 4,
                    words: supervisor.fetch(1, ticket).expect("next frame"),
                    ..Registers::default()
                }
            })
            .expect("input handover");
            assert_eq!(prompt.tag, 4);
            assert_eq!(prompt.words, expected);
        }
        assert_eq!(supervisor.fetch(1, ticket), Err(Error::Stale));

        for (index, words) in reply.frames().enumerate() {
            let request = Registers {
                tag: 4,
                words,
                ..fetch
            };
            let ack = exchange(&worker, request, &service, receiver, |frame| {
                let staged = supervisor.fragment(2, ticket, frame.tag, frame.words);
                assert_eq!(staged, Ok((index + 1 == count).then_some(&reply)));
                Registers::default()
            });
            assert_eq!(ack, Ok(Registers::default()));
        }
        assert_eq!(supervisor.remaining(2)?.bytes, 0);
        assert!(output.0.borrow().is_empty());

        match outcome {
            Some(Durable) => {
                supervisor.finish(3, ticket, Durable)?;
                assert_eq!(supervisor.finish(4, ticket, Durable), Err(Error::Stale));
                assert_eq!(*output.0.borrow(), [(ticket, reply.as_str().to_owned())]);
                continue;
            }
            Some(Failed) => {
                assert_eq!(supervisor.finish(3, ticket, Failed), Err(Error::Storage));
            }
            None => {
                supervisor.stop();
                port.0
                    .set(Generation::FIRST.next().expect("second generation"));
                let mut delivered = false;
                let late = exchange(&worker, fetch, &service, receiver, |_| {
                    delivered = true;
                    Registers::default()
                });
                assert!(!delivered);
                assert_eq!(late, Err(DataError::InvalidHandle));
            }
        }
        assert_eq!(supervisor.finish(4, ticket, Durable), Err(Error::Stopped));
        assert!(output.0.borrow().is_empty());
    }
    Ok(())
}
