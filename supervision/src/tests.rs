// SPDX-License-Identifier: GPL-3.0-or-later

use super::Storage::{Durable, Failed};
use super::{Error, Grant, Message, Sink, Supervisor, Ticket};

const GRANT: Grant = Grant {
    expires_at: 10,
    turns: 2,
    bytes: 32,
};

#[derive(Default)]
struct Destination {
    refuse: bool,
    attempts: usize,
    delivered: Option<(Ticket, String)>,
}

impl Sink for Destination {
    fn try_deliver(&mut self, ticket: Ticket, reply: &Message) -> bool {
        self.attempts += 1;
        if self.refuse {
            return false;
        }
        self.delivered = Some((ticket, reply.as_str().to_owned()));
        true
    }
}

#[expect(
    clippy::expect_used,
    reason = "test fixtures use short printable lines"
)]
fn line(text: &str) -> Message {
    Message::new(text).expect("valid test line")
}

#[test]
fn only_one_matching_durable_outcome_can_release_the_frozen_reply() -> Result<(), Error> {
    let mut service = Supervisor::new(1, Destination::default());
    let mut other = Supervisor::new(2, Destination::default());
    service.start(0, GRANT)?;
    other.start(0, GRANT)?;
    let ticket = service.admit(1, &line("first"))?;
    let foreign = other.admit(1, &line("other"))?;
    assert_ne!(ticket, foreign);
    assert_eq!(service.admit(1, &line("next")), Err(Error::Busy));
    assert_eq!(service.finish(1, ticket, Durable), Err(Error::Stale));
    assert_eq!(service.stage(2, foreign, line("wrong")), Err(Error::Stale));
    let staged = service.stage(2, ticket, line("STOP"));
    assert!(!format!("{staged:?}").contains("STOP"));
    assert_eq!(staged?.as_str(), "STOP");
    assert_eq!(service.stage(2, ticket, line("replace")), Err(Error::Stale));
    assert_eq!(service.admit(2, &line("next")), Err(Error::Busy));
    for outcome in [Durable, Failed] {
        assert_eq!(service.finish(3, foreign, outcome), Err(Error::Stale));
    }
    assert!(!format!("{service:?}").contains("STOP"));
    assert_eq!(service.sink.attempts, 0);
    service.finish(3, ticket, Durable)?;
    assert_eq!(service.finish(3, ticket, Durable), Err(Error::Stale));
    assert_eq!(service.sink.attempts, 1);
    assert_eq!(service.sink.delivered, Some((ticket, "STOP".to_owned())));
    assert!(!format!("{service:?}").contains("STOP"));
    assert_eq!(service.remaining(4)?.turns, 1);
    Ok(())
}

#[test]
fn stop_and_restore_invalidate_every_stage_even_across_restart() -> Result<(), Error> {
    for invalidate in [Supervisor::stop, Supervisor::restore] {
        let mut service = Supervisor::new(1, Destination::default());
        assert_eq!(service.admit(0, &line("x")), Err(Error::Stopped));
        service.start(0, GRANT)?;
        let first = service.admit(1, &line("x"))?;
        invalidate(&mut service);
        assert_eq!(service.stage(2, first, line("late")), Err(Error::Stopped));
        service.start(3, GRANT)?;
        let second = service.admit(3, &line("x"))?;
        assert_eq!(service.stage(4, first, line("old")), Err(Error::Stale));
        service.stage(4, second, line("gone"))?;
        invalidate(&mut service);
        invalidate(&mut service);
        assert_eq!(service.finish(5, second, Durable), Err(Error::Stopped));
        service.start(6, GRANT)?;
        let third = service.admit(6, &line("x"))?;
        service.stage(7, third, line("live"))?;
        assert_eq!(service.finish(8, second, Durable), Err(Error::Stale));
        service.finish(9, third, Durable)?;
        assert_eq!(service.sink.attempts, 1);
        assert_eq!(service.sink.delivered, Some((third, "live".to_owned())));
    }
    Ok(())
}

#[test]
fn deadline_excludes_the_exact_tick_at_every_boundary() -> Result<(), Error> {
    let mut service = Supervisor::new(1, Destination::default());
    service.start(0, GRANT)?;
    assert_eq!(service.admit(10, &line("x")), Err(Error::Expired));
    assert_eq!(service.start(10, GRANT), Err(Error::Expired));

    service.start(
        10,
        Grant {
            expires_at: 20,
            ..GRANT
        },
    )?;
    let first = service.admit(19, &line("x"))?;
    assert_eq!(service.stage(20, first, line("x")), Err(Error::Expired));

    service.start(
        20,
        Grant {
            expires_at: 30,
            ..GRANT
        },
    )?;
    let next = service.admit(28, &line("x"))?;
    service.stage(29, next, line("x"))?;
    assert_eq!(service.finish(30, next, Durable), Err(Error::Expired));
    assert_eq!(service.remaining(30), Err(Error::Stopped));
    assert_eq!(service.sink.attempts, 0);
    Ok(())
}

#[test]
fn byte_limit_counts_both_directions_and_prevents_replacement() -> Result<(), Error> {
    let mut service = Supervisor::new(1, Destination::default());
    let grant = Grant { bytes: 4, ..GRANT };
    assert_eq!(
        service.start(0, Grant { bytes: 1, ..grant }),
        Err(Error::Budget)
    );
    assert_eq!(
        service.start(0, Grant { turns: 0, ..grant }),
        Err(Error::Budget)
    );
    service.start(0, grant)?;
    assert_eq!(service.admit(1, &line("1234")), Err(Error::Budget));
    assert_eq!(service.remaining(1)?, grant);
    let first = service.admit(1, &line("12"))?;
    assert_eq!(service.start(1, GRANT), Err(Error::Busy));
    assert_eq!(service.stage(2, first, line("345")), Err(Error::Budget));
    assert_eq!(service.stage(2, first, line("3")), Err(Error::Stale));
    let next = service.admit(3, &line("3"))?;
    service.stage(4, next, line("4"))?;
    assert_eq!(service.remaining(4)?.bytes, 0);
    service.finish(5, next, Durable)?;
    assert_eq!(service.sink.attempts, 1);
    Ok(())
}

#[test]
fn failed_storage_and_busy_sink_consume_the_turn_without_retries() -> Result<(), Error> {
    let mut service = Supervisor::new(1, Destination::default());
    service.start(0, GRANT)?;
    let first = service.admit(1, &line("a"))?;
    service.stage(2, first, line("b"))?;
    assert_eq!(service.finish(3, first, Failed), Err(Error::Storage));
    assert_eq!(service.finish(3, first, Durable), Err(Error::Stopped));
    assert_eq!(service.admit(3, &line("again")), Err(Error::Stopped));
    assert_eq!(service.sink.attempts, 0);
    service.start(4, Grant { turns: 1, ..GRANT })?;
    service.sink.refuse = true;
    let second = service.admit(4, &line("c"))?;
    service.stage(5, second, line("d"))?;
    assert_eq!(service.finish(6, second, Durable), Err(Error::Delivery));
    assert_eq!(service.finish(6, second, Durable), Err(Error::Stale));
    assert_eq!(service.sink.attempts, 1);
    assert_eq!(service.sink.delivered, None);
    assert_eq!(service.remaining(7)?.bytes, GRANT.bytes - 2);
    assert_eq!(service.admit(7, &line("next")), Err(Error::Budget));
    Ok(())
}

#[test]
fn last_ticket_cannot_wrap_after_restart() -> Result<(), Error> {
    let mut service = Supervisor::new(1, Destination::default());
    service.last.sequence = u64::MAX - 1;
    service.start(0, GRANT)?;
    assert_eq!(service.admit(1, &line("a"))?.sequence, u64::MAX);
    service.restore();
    service.start(2, GRANT)?;
    assert_eq!(service.admit(3, &line("b")), Err(Error::Exhausted));
    assert_eq!(service.remaining(3)?, GRANT);
    Ok(())
}

#[test]
fn all_line_lengths_round_trip_and_charge_their_total_once() -> Result<(), Error> {
    for len in 1..=super::text::MAX_BYTES {
        let mut service = Supervisor::new(1, Destination::default());
        service.start(
            0,
            Grant {
                bytes: len + 1,
                ..GRANT
            },
        )?;
        let ticket = service.admit(0, &line("?"))?;
        let text = "a".repeat(len);
        let message = line(&text);
        let mut count = 0;
        for frame in message.frames() {
            count += 1;
            let staged = service.fragment(1, ticket, 4, frame)?;
            if count == len.div_ceil(24) {
                assert_eq!(staged.map(Message::as_str), Some(text.as_str()));
            } else {
                assert_eq!(staged, None);
                assert_eq!(service.finish(1, ticket, Durable), Err(Error::Stale));
            }
            assert_eq!(service.remaining(1)?.bytes, 0);
        }
        assert_eq!(count, len.div_ceil(24));
        service.finish(2, ticket, Durable)?;
        assert_eq!(service.sink.delivered, Some((ticket, text)));
    }
    Ok(())
}

#[test]
fn malformed_frames_cannot_release_a_prefix_or_restart_the_turn() -> Result<(), Error> {
    for (tag, words, error) in [
        (3, [1, 65, 0, 0], Error::Malformed),
        (0x84, [1, 65, 0, 0], Error::Malformed),
        (4, [0, 0, 0, 0], Error::Malformed),
        (4, [257, 65, 0, 0], Error::Malformed),
        (4, [0x1_0001, 65, 0, 0], Error::Malformed),
        (4, [(1 << 63) | 1, 65, 0, 0], Error::Malformed),
        (4, [1, 0x4241, 0, 0], Error::Malformed),
        (4, [1, 65, 0, 1], Error::Malformed),
        (4, [1, 0x1b, 0, 0], Error::Malformed),
        (4, [1, 0xff, 0, 0], Error::Malformed),
        (4, [1, 32, 0, 0], Error::Malformed),
        (4, [32, 0, 0, 0], Error::Budget),
    ] {
        let mut service = Supervisor::new(1, Destination::default());
        service.start(0, GRANT)?;
        let ticket = service.admit(1, &line("?"))?;
        assert_eq!(service.fragment(2, ticket, tag, words), Err(error));
        assert_eq!(service.stage(2, ticket, line("retry")), Err(Error::Stale));
        assert_eq!(service.finish(3, ticket, Durable), Err(Error::Stale));
        assert_eq!(service.sink.attempts, 0);
    }
    Ok(())
}

const WORD: u64 = u64::from_le_bytes(*b"abcdefgh");

#[test]
fn cancelling_an_input_discards_its_suffix() -> Result<(), Error> {
    let mut service = Supervisor::new(1, Destination::default());
    service.start(0, GRANT)?;
    let old = service.queue_input(0, line(&"x".repeat(25)))?;
    assert_eq!(service.remaining(0)?.bytes, 7);
    service.fetch(1, old)?;
    assert_eq!(service.stage(1, old, line("early")), Err(Error::Stale));
    assert_eq!(
        service.fragment(1, old, 4, [1, 65, 0, 0]),
        Err(Error::Stale)
    );
    service.stop();
    assert_eq!(service.fetch(2, old), Err(Error::Stopped));
    service.start(3, GRANT)?;
    let current = service.queue_input(3, line(&"a".repeat(25)))?;
    assert_eq!(service.fetch(3, old), Err(Error::Stale));
    assert_eq!(
        service.fetch(4, current)?,
        [
            25,
            u64::from_le_bytes(*b"aaaaaaaa"),
            u64::from_le_bytes(*b"aaaaaaaa"),
            u64::from_le_bytes(*b"aaaaaaaa")
        ]
    );
    assert_eq!(service.remaining(4)?.bytes, 7);
    assert_eq!(service.fetch(10, current), Err(Error::Expired));
    assert_eq!(service.fetch(10, current), Err(Error::Stopped));
    Ok(())
}

#[test]
fn gap_repeat_or_changed_size_discards_the_partial_reply() -> Result<(), Error> {
    // Repeated first frame, overlap at byte 23, gap at byte 24, changed total.
    for next in [25, 0x17_0019, 0x19_0019, 0x18_001a] {
        let mut service = Supervisor::new(1, Destination::default());
        service.start(0, GRANT)?;
        let ticket = service.admit(0, &line("?"))?;
        assert_eq!(
            service.fragment(1, ticket, 4, [25, WORD, WORD, WORD])?,
            None
        );
        assert_eq!(service.stage(2, ticket, line("replace")), Err(Error::Stale));
        assert_eq!(
            service.fragment(3, ticket, 4, [next, 65, 0, 0]),
            Err(Error::Malformed)
        );
        assert_eq!(service.finish(4, ticket, Durable), Err(Error::Stale));
        assert_eq!(service.remaining(5)?.bytes, 6);
        assert_eq!(service.sink.attempts, 0);
    }
    Ok(())
}

#[test]
fn expiry_or_restore_between_fragments_cannot_revive_a_prefix() -> Result<(), Error> {
    let mut service = Supervisor::new(1, Destination::default());
    service.start(0, GRANT)?;
    let old = service.admit(0, &line("?"))?;
    let first = [25, WORD, WORD, WORD];
    let last = [0x18_0019, 65, 0, 0];
    assert_eq!(service.fragment(1, old, 4, first)?, None);
    service.restore();
    assert_eq!(service.fragment(2, old, 4, last), Err(Error::Stopped));
    service.start(3, GRANT)?;
    let ticket = service.admit(4, &line("?"))?;
    assert_eq!(service.fragment(5, ticket, 4, first)?, None);
    assert_eq!(service.fragment(6, old, 4, last), Err(Error::Stale));
    assert_eq!(service.fragment(10, ticket, 4, last), Err(Error::Expired));
    assert_eq!(service.finish(11, ticket, Durable), Err(Error::Stopped));
    assert_eq!(service.sink.attempts, 0);
    Ok(())
}
