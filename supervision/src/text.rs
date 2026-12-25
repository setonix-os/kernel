// SPDX-License-Identifier: GPL-3.0-or-later

//! One bounded line of text. The trusted renderer owns line breaks and
//! framing. Display literally. Never parse commands or roles from text.

use core::fmt;

/// Maximum bytes in one reassembled message.
pub const MAX_BYTES: usize = 256;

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

#[cfg(test)]
mod tests {
    use super::{MAX_BYTES, Message, TextError};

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
