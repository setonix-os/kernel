// SPDX-License-Identifier: GPL-3.0-or-later

//! One bounded line of text. The trusted renderer owns line breaks and
//! framing. Display literally. Never parse commands or roles from text.

use crate::Error;
use core::fmt;

/// Maximum bytes in one reassembled message.
pub const MAX_BYTES: usize = 256;
const PAYLOAD: usize = 24;
const _: () = assert!(MAX_BYTES <= 0xffff);

/// Invalid messages are rejected in full.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextError {
    /// No visible content.
    Empty,
    /// Message exceeds the fixed buffer.
    TooLong,
    /// Byte outside printable ASCII.
    InvalidByte,
}

/// A checked single line. Debug output never includes the contents.
#[derive(Eq, PartialEq)]
pub struct Message {
    bytes: [u8; MAX_BYTES],
    len: usize,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Message(<redacted>)")
    }
}

impl Message {
    /// Encode a complete line for the four-word data profile (tag 4).
    /// The low 16 bits of word zero hold the total byte count and the
    /// next 16 hold the byte offset. Payload words are little-endian.
    #[must_use]
    pub fn frames(&self) -> impl ExactSizeIterator<Item = [u64; 4]> + '_ {
        let [len_lo, len_hi] = u16::try_from(self.len).unwrap_or_default().to_le_bytes();
        self.as_str()
            .as_bytes()
            .chunks(PAYLOAD)
            .enumerate()
            .map(move |(i, part)| {
                // The offset is strictly below the length. The remaining
                // four bytes of the header are reserved and always zero.
                let [lo, hi] = u16::try_from(i * PAYLOAD).unwrap_or_default().to_le_bytes();
                let header = u64::from_le_bytes([len_lo, len_hi, lo, hi, 0, 0, 0, 0]);
                let mut words = [header, 0, 0, 0];
                for (slot, bytes) in words.iter_mut().skip(1).zip(part.chunks(8)) {
                    let mut padded = [0; 8];
                    for (out, byte) in padded.iter_mut().zip(bytes) {
                        *out = *byte;
                    }
                    *slot = u64::from_le_bytes(padded);
                }
                words
            })
    }

    /// Check the entire line before copying it into the fixed buffer.
    ///
    /// # Errors
    ///
    /// Reject empty or blank lines, overlength text, non-ASCII characters
    /// and control bytes, including terminal escapes and line separators.
    pub fn new(text: &str) -> Result<Self, TextError> {
        let mut bytes = [0; MAX_BYTES];
        let len = text.len();
        let slot = bytes.get_mut(..len).ok_or(TextError::TooLong)?;
        if !text.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
            return Err(TextError::InvalidByte);
        }
        if text.bytes().all(|b| b == b' ') {
            return Err(TextError::Empty);
        }
        slot.copy_from_slice(text.as_bytes());
        Ok(Self { bytes, len })
    }

    /// The approved bytes, without padding or a trailing newline.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.bytes
            .get(..self.len)
            .and_then(|b| core::str::from_utf8(b).ok())
            .unwrap_or_default()
    }
}

/// One ticket owns this buffer. STOP drops it with the pending turn.
pub(super) struct Assembly {
    bytes: [u8; MAX_BYTES],
    filled: usize,
    total: usize,
}

impl Assembly {
    pub(super) const fn new() -> Self {
        Self {
            bytes: [0; MAX_BYTES],
            filled: 0,
            total: 0,
        }
    }

    pub(super) fn push(
        &mut self,
        tag: u64,
        [header, a, b, c]: [u64; 4],
        budget: &mut usize,
    ) -> Result<Option<Message>, Error> {
        let total = usize::try_from(header & 0xffff).map_err(|_| Error::Malformed)?;
        let offset = usize::try_from(header >> 16).map_err(|_| Error::Malformed)?;
        if tag != 4 || !(1..=MAX_BYTES).contains(&total) || offset != self.filled {
            return Err(Error::Malformed);
        }
        if self.filled == 0 {
            *budget = budget.checked_sub(total).ok_or(Error::Budget)?;
            self.total = total;
        } else if total != self.total {
            return Err(Error::Malformed);
        }
        let end = (offset + PAYLOAD).min(total);
        let slot = self.bytes.get_mut(offset..end).ok_or(Error::Malformed)?;
        let mut payload = [a, b, c].into_iter().flat_map(u64::to_le_bytes);
        for out in slot {
            *out = payload.next().ok_or(Error::Malformed)?;
        }
        if payload.any(|b| b != 0) {
            return Err(Error::Malformed);
        }
        self.filled = end;
        if end < total {
            return Ok(None);
        }
        let bytes = self.bytes.get(..total).ok_or(Error::Malformed)?;
        let line = core::str::from_utf8(bytes).map_err(|_| Error::Malformed)?;
        Message::new(line).map(Some).map_err(|_| Error::Malformed)
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_BYTES, Message, TextError};

    #[test]
    fn frame_headers_keep_both_fields_and_padding_in_wire_order() -> Result<(), TextError> {
        let line = Message::new(&"a".repeat(256))?;
        let payload = 0x6161_6161_6161_6161;
        let mut frames = line.frames();
        assert_eq!(frames.len(), 11);
        assert_eq!(frames.next(), Some([0x0100, payload, payload, payload]));
        assert_eq!(
            frames.next(),
            Some([0x0018_0100, payload, payload, payload])
        );
        assert_eq!(frames.last(), Some([0x00f0_0100, payload, payload, 0]));
        Ok(())
    }

    #[test]
    fn only_a_complete_printable_line_is_admitted() {
        for byte in 0_u8..=127 {
            let line = format!("a{}b", char::from(byte));
            let message = Message::new(&line);
            if (32..=126).contains(&byte) {
                assert_eq!(message.as_ref().map(Message::as_str), Ok(line.as_str()));
            } else {
                assert_eq!(message.err(), Some(TextError::InvalidByte));
            }
        }
        for text in ["", "  "] {
            assert_eq!(Message::new(text).err(), Some(TextError::Empty));
        }
        for text in ["a\u{9b}b", "a\u{202e}b", "a\r\nb", "a\x1b[0mb"] {
            assert_eq!(Message::new(text).err(), Some(TextError::InvalidByte));
        }
        let full = "x".repeat(MAX_BYTES);
        assert_eq!(
            Message::new(&full).as_ref().map(Message::as_str),
            Ok(full.as_str())
        );
        assert_eq!(Message::new(&(full + "x")).err(), Some(TextError::TooLong));
        assert!(!format!("{:?}", Message::new("private")).contains("private"));
    }
}
