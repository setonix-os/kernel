// SPDX-License-Identifier: GPL-3.0-or-later

//! Data-only synchronous calls using four register words (RFC-0004 §6,
//! RFC-0007 §5).
//!
//! No shared buffer and no path for transferring authority.
//! The diagnostic supplies a local service in place of a scheduled server.

use crate::{CALL, Registers};
use setonix_capability::{CapabilityTable, Handle, ObjectRef, Rights};

/// A trusted reference to a communication endpoint. Equality of handle
/// words says nothing about identity across different tables.
pub trait Endpoint: ObjectRef {
    /// Compare stable underlying object identities, ignoring handle values.
    fn same_endpoint(&self, other: &Self) -> bool;
}

/// A request or reply was refused before its delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DataError {
    /// This operation accepts only a synchronous call.
    InvalidOperation,
    /// Bad length, reserved flag, or label outside this profile.
    InvalidArgument,
    /// A valid general IPC message requires attachments or extra storage.
    NoBuffer,
    /// The sender, receiver or endpoint is no longer live.
    InvalidHandle,
    /// The caller needs WRITE and the service needs READ.
    InsufficientRights,
    /// The two handles name different objects.
    DifferentEndpoint,
}

fn copy_data(input: Registers) -> Result<Registers, DataError> {
    let length = input.tag & 0x7f;
    // Bits 7 and 8 count attached capabilities. Neither side accepts
    // attachments, labels, notification badges or out-of-line words.
    if input.tag >> 9 != 0 || length > 64 {
        return Err(DataError::InvalidArgument);
    }
    if input.tag & 0x180 != 0 || length > 4 {
        return Err(DataError::NoBuffer);
    }
    let mut output = Registers {
        tag: length,
        ..Registers::default()
    };
    let count = usize::try_from(length).map_err(|_| DataError::InvalidArgument)?;
    for (out, word) in output.words.iter_mut().zip(input.words).take(count) {
        *out = word;
    }
    Ok(output)
}

/// Deliver one data-only request and, if both grants remain live, one reply.
///
/// Only the declared payload crosses either way. The reply returns to this
/// caller, never to a destination specified in the payload. Handle-shaped
/// words are ordinary data and must never be resolved on the peer's behalf.
///
/// The trusted caller serialises each delivery with destruction. Destruction
/// between deliveries cancels a pending reply. The service must not commit
/// external effects on behalf of the caller without its own authorisation.
/// There is no scheduling or buffering in this reference path.
///
/// # Errors
///
/// A [`DataError`] on input prevents the service from running. On a
/// rejected reply no data returns, but the service has seen the request.
pub fn exchange<E: Endpoint, const C: usize, const S: usize>(
    client: &CapabilityTable<E, C>,
    request: Registers,
    server: &CapabilityTable<E, S>,
    receiver: Handle,
    service: impl FnOnce(Registers) -> Registers,
) -> Result<Registers, DataError> {
    if request.number != CALL {
        return Err(DataError::InvalidOperation);
    }
    let sender = Handle::from_word(request.handle).ok_or(DataError::InvalidHandle)?;
    let authorise = || {
        let tx = client
            .resolve(sender)
            .map_err(|_| DataError::InvalidHandle)?;
        let rx = server
            .resolve(receiver)
            .map_err(|_| DataError::InvalidHandle)?;
        if !tx.rights().contains(Rights::WRITE) || !rx.rights().contains(Rights::READ) {
            return Err(DataError::InsufficientRights);
        }
        if !tx.object().same_endpoint(rx.object()) {
            return Err(DataError::DifferentEndpoint);
        }
        Ok(())
    };
    authorise()?;
    let response = service(copy_data(request)?);
    authorise()?;
    copy_data(response)
}
