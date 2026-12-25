// SPDX-License-Identifier: GPL-3.0-or-later

//! Match ordered boot markers on the live serial stream, including an unterminated line.

use std::{
    io::{self, Read, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use crate::Result;

pub(super) fn expect(
    reader: impl Read + Send + 'static,
    markers: &[&str],
    timeout: Duration,
) -> Result<()> {
    // Keep at most one chunk queued if the guest writes faster than the host logs it.
    let (sender, receiver) = mpsc::sync_channel(1);
    let reader_thread = thread::Builder::new().spawn(move || {
        let mut reader = reader;
        let mut buffer = [0; 4096];
        loop {
            let chunk = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(size) => buffer.get(..size).map(<[u8]>::to_vec).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid serial read length")
                }),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => Err(error),
            };
            let failed = chunk.is_err();
            if sender.send(chunk).is_err() || failed {
                break;
            }
        }
    })?;
    // The test may finish while the reader is still waiting for EOF.
    // Detach it so the caller can stop QEMU and close the pipe.
    drop(reader_thread);
    match_chunks(&receiver, markers, timeout, &mut io::stdout().lock())
}

fn match_chunks(
    receiver: &Receiver<io::Result<Vec<u8>>>,
    markers: &[&str],
    timeout: Duration,
    log: &mut impl Write,
) -> Result<()> {
    if markers.contains(&"") {
        return Err("the expected boot marker must contain at least one byte".into());
    }
    let mut markers = markers.iter().copied();
    let mut marker = markers
        .next()
        .ok_or("boot-test requires --expect <string>")?;
    let start = Instant::now();
    let mut window = Vec::new();
    let mut pending = Vec::new();
    let mut saw_output = false;
    let mut line_start = true;
    let matched: Result<bool> = 'receive: loop {
        let Some(remaining) = timeout.checked_sub(start.elapsed()) else {
            break Ok(false);
        };
        let chunk = match receiver.recv_timeout(remaining) {
            Ok(Ok(chunk)) => chunk,
            Ok(Err(error)) => break Err(format!("could not read the QEMU console: {error}").into()),
            Err(RecvTimeoutError::Timeout) => break Ok(false),
            Err(RecvTimeoutError::Disconnected) => {
                break Err(format!(
                    "QEMU closed its console before emitting {marker:?}; see its stderr above"
                )
                .into());
            }
        };
        saw_output = true;
        write_chunk(log, &mut line_start, &mut pending, &chunk)?;
        log.flush()?;

        window.extend_from_slice(&chunk);
        let mut unread = window.as_slice();
        while let Some(offset) = unread
            .windows(marker.len())
            .position(|bytes| bytes == marker.as_bytes())
        {
            unread = unread
                .get(offset + marker.len()..)
                .ok_or("invalid marker boundary")?;
            let Some(next) = markers.next() else {
                break 'receive Ok(true);
            };
            marker = next;
        }
        // Only bytes after the last complete match can start the next marker.
        let keep = unread.len().min(marker.len() - 1);
        let discard = window.len() - keep;
        window.drain(..discard);
    };
    if !pending.is_empty() {
        write_text(log, &mut line_start, "�")?;
    }
    if !line_start {
        writeln!(log)?;
    }
    if matched? {
        Ok(())
    } else if saw_output {
        Err(format!(
            "{marker:?} did not appear within {}s; see the console output above",
            timeout.as_secs()
        )
        .into())
    } else {
        Err(format!("no console output at all within {}s. Check the kernel load address, entry symbol and stack.", timeout.as_secs()).into())
    }
}

// A Windows console accepts only complete UTF-8. Keep an unfinished character for the
// next read (at most three bytes), and replace malformed guest bytes only in the log.
fn write_chunk(
    log: &mut impl Write,
    line_start: &mut bool,
    pending: &mut Vec<u8>,
    chunk: &[u8],
) -> io::Result<()> {
    pending.extend_from_slice(chunk);
    let incomplete = pending.utf8_chunks().last().map_or(0, |part| {
        let tail = part.invalid();
        if str::from_utf8(tail).is_err_and(|e| e.error_len().is_none()) {
            tail.len()
        } else {
            0
        }
    });
    let ready = pending.len() - incomplete;
    let bytes = pending
        .get(..ready)
        .ok_or_else(|| io::Error::other("invalid UTF-8 boundary"))?;
    write_text(log, line_start, &String::from_utf8_lossy(bytes))?;
    pending.drain(..ready);
    Ok(())
}

fn write_text(log: &mut impl Write, line_start: &mut bool, text: &str) -> io::Result<()> {
    for part in text.split_inclusive('\n') {
        if *line_start {
            log.write_all(b"  qemu | ")?;
        }
        log.write_all(part.as_bytes())?;
        *line_start = part.ends_with('\n');
    }
    Ok(())
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "test channels and expected matches must succeed"
)]
mod tests {
    use super::*;

    #[test]
    fn threaded_match_releases_the_reader_without_waiting_for_eof() -> Result<()> {
        struct Fragments {
            reads: usize,
            stopped: mpsc::Sender<usize>,
        }

        impl Read for Fragments {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.reads += 1;
                let mut part: &[u8] = match self.reads {
                    1 => return Err(io::ErrorKind::Interrupted.into()),
                    2 => b"Ka",
                    3 => b"ya! r",
                    4 => b"eady",
                    // The guest keeps producing data until the receiver
                    // closes. No read signals EOF.
                    _ => b" ",
                };
                part.read(buf)
            }
        }

        impl Drop for Fragments {
            fn drop(&mut self) {
                if self.stopped.send(self.reads).is_err() {
                    eprintln!("serial test ended before the reader exited");
                }
            }
        }

        let (stopped, done) = mpsc::channel();
        let reader = Fragments { reads: 0, stopped };
        expect(reader, &["Kaya!", "ready"], Duration::from_secs(5))?;
        // At most one extra chunk can be queued and one send can block.
        let reads = done.recv_timeout(Duration::from_secs(5))?;
        assert!((4..=6).contains(&reads));
        Ok(())
    }

    #[test]
    fn impossible_read_length_reports_an_error_without_panicking() {
        struct InvalidLength;
        impl Read for InvalidLength {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                Ok(buf.len() + 1)
            }
        }
        let err = expect(InvalidLength, &["Kaya!"], Duration::from_secs(2)).unwrap_err();
        assert!(err.to_string().contains("invalid serial read length"));
    }

    #[derive(Default)]
    struct Utf8Console(String);

    impl Write for Utf8Console {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .push_str(str::from_utf8(bytes).map_err(io::Error::other)?);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn matches_partial_lines_across_reads_while_the_pipe_is_still_open() {
        let (sender, receiver) = mpsc::channel();
        for bytes in [&b"\xff\r\nK"[..], b"aya! \xe2", b"\x80", b"\xa2"] {
            sender.send(Ok(bytes.to_vec())).unwrap();
        }
        let mut log = Utf8Console::default();
        match_chunks(&receiver, &["Kaya! •"], Duration::from_secs(2), &mut log).unwrap();
        assert_eq!(log.0, "  qemu | �\r\n  qemu | Kaya! •\n");
    }

    #[test]
    fn consumes_ordered_markers_across_and_within_reads() {
        let (sender, receiver) = mpsc::channel();
        for bytes in [&b"before AB"[..], b"CABC E", b"ND after"] {
            sender.send(Ok(bytes.to_vec())).unwrap();
        }
        match_chunks(
            &receiver,
            &["ABC", "ABC", "END"],
            Duration::from_secs(2),
            &mut io::sink(),
        )
        .unwrap();
    }

    #[test]
    fn reports_the_next_missing_marker_for_reversed_or_overlapping_output() {
        for (markers, output, missing) in [
            (["first", "last"], b"last first".as_slice(), "last"),
            (["ABA", "ABA"], b"ABABA".as_slice(), "ABA"),
        ] {
            let (sender, receiver) = mpsc::channel();
            sender.send(Ok(output.to_vec())).unwrap();
            drop(sender);
            let error = match_chunks(&receiver, &markers, Duration::from_secs(2), &mut io::sink())
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("before emitting {missing:?}"))
            );
        }
    }

    #[test]
    fn preserves_a_partial_line_when_the_console_read_fails() {
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(b"last \xf0\x9f".to_vec())).unwrap();
        sender
            .send(Err(io::Error::other("reader stopped")))
            .unwrap();
        let mut log = Vec::new();
        let error =
            match_chunks(&receiver, &["Kaya!"], Duration::from_secs(2), &mut log).unwrap_err();
        assert!(error.to_string().contains("QEMU console: reader stopped"));
        assert_eq!(str::from_utf8(&log).unwrap(), "  qemu | last �\n");
    }

    #[test]
    fn a_replacement_in_the_log_cannot_satisfy_the_boot_marker() {
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(vec![0xff])).unwrap();
        drop(sender);
        let mut log = Utf8Console::default();
        let error = match_chunks(&receiver, &["�"], Duration::from_secs(2), &mut log).unwrap_err();
        assert!(error.to_string().contains("closed its console"));
        assert_eq!(log.0, "  qemu | �\n");
    }

    #[test]
    fn reports_a_closed_pipe_and_a_silent_guest_separately() {
        let (sender, receiver) = mpsc::channel();
        let silent =
            match_chunks(&receiver, &["Kaya!"], Duration::ZERO, &mut io::sink()).unwrap_err();
        assert!(silent.to_string().contains("no console output"));
        drop(sender);
        let closed = match_chunks(
            &receiver,
            &["Kaya!"],
            Duration::from_secs(2),
            &mut io::sink(),
        )
        .unwrap_err();
        assert!(closed.to_string().contains("closed its console"));
    }
}
