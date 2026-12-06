// SPDX-License-Identifier: GPL-3.0-or-later

//! Match a boot marker on the live serial stream, including an unterminated line.

use std::{
    io::{self, Read, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use crate::Result;

pub(super) fn expect(
    reader: impl Read + Send + 'static,
    marker: &str,
    timeout: Duration,
) -> Result<()> {
    // Keep at most one chunk queued if the guest writes faster than the host logs it.
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut reader = reader;
        let mut buffer = [0; 4096];
        loop {
            let chunk = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(size) => Ok(buffer[..size].to_vec()),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    let _ = sender.send(Err(error));
                    break;
                }
            };
            if sender.send(chunk).is_err() {
                break;
            }
        }
    });
    match_chunks(&receiver, marker, timeout, &mut io::stdout().lock())
}

fn match_chunks(
    receiver: &Receiver<io::Result<Vec<u8>>>,
    marker: &str,
    timeout: Duration,
    log: &mut impl Write,
) -> Result<()> {
    if marker.is_empty() {
        return Err("the expected boot marker must contain at least one byte".into());
    }
    let start = Instant::now();
    let mut window = Vec::new();
    let mut pending = Vec::new();
    let mut saw_output = false;
    let mut line_start = true;
    let matched: Result<bool> = loop {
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
        if window
            .windows(marker.len())
            .any(|bytes| bytes == marker.as_bytes())
        {
            break Ok(true);
        }
        // Only this suffix can begin a match that finishes in the next read.
        let discard = window.len().saturating_sub(marker.len() - 1);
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
    write_text(log, line_start, &String::from_utf8_lossy(&pending[..ready]))?;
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
mod tests {
    use super::*;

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
        match_chunks(&receiver, "Kaya! •", Duration::from_secs(2), &mut log).unwrap();
        assert_eq!(log.0, "  qemu | �\r\n  qemu | Kaya! •\n");
    }

    #[test]
    fn preserves_a_partial_line_when_the_console_read_fails() {
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(b"last \xf0\x9f".to_vec())).unwrap();
        sender
            .send(Err(io::Error::other("reader stopped")))
            .unwrap();
        let mut log = Vec::new();
        let error = match_chunks(&receiver, "Kaya!", Duration::from_secs(2), &mut log).unwrap_err();
        assert!(error.to_string().contains("QEMU console: reader stopped"));
        assert_eq!(str::from_utf8(&log).unwrap(), "  qemu | last �\n");
    }

    #[test]
    fn a_replacement_in_the_log_cannot_satisfy_the_boot_marker() {
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(vec![0xff])).unwrap();
        drop(sender);
        let mut log = Utf8Console::default();
        let error = match_chunks(&receiver, "�", Duration::from_secs(2), &mut log).unwrap_err();
        assert!(error.to_string().contains("closed its console"));
        assert_eq!(log.0, "  qemu | �\n");
    }

    #[test]
    fn reports_a_closed_pipe_and_a_silent_guest_separately() {
        let (sender, receiver) = mpsc::channel();
        let silent = match_chunks(&receiver, "Kaya!", Duration::ZERO, &mut io::sink()).unwrap_err();
        assert!(silent.to_string().contains("no console output"));
        drop(sender);
        let closed =
            match_chunks(&receiver, "Kaya!", Duration::from_secs(2), &mut io::sink()).unwrap_err();
        assert!(closed.to_string().contains("closed its console"));
    }
}
