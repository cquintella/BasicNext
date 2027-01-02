// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `HOST.Net` lookups shared by both backends — `Ping`, `Neighbor`,
//! `Reverse`, `Resolve` — with timeout validation and their `Error`s.

use std::time::Duration;

use super::error::{Failure, NetError, checked_timeout};
use super::{Address, NeighborError, PingError, PingReply, ReverseError, RunSystemProgram};

/// `HOST.Net.Ping(address, timeout)`.
///
/// # Errors
///
/// An invalid timeout, no reply in time, an unreachable destination, missing
/// ICMP permission, or an operating-system failure.
pub fn ping_address(address: Address, timeout_ms: i128) -> Result<PingReply, NetError> {
    const OPERATION: &str = "HOST.Net.Ping";
    let action = format!("ping {address}");
    let timeout = checked_timeout(OPERATION, &action, timeout_ms)?;
    super::ping(address, timeout).map_err(|error| {
        let failure = match error {
            PingError::Timeout => Failure::Timeout(millis(timeout)),
            PingError::Unreachable => {
                Failure::Unreachable(format!("{address} reported the destination unreachable"))
            }
            PingError::PermissionDenied => Failure::PermissionDenied(
                "the host does not permit ICMP sockets for this process".into(),
            ),
            PingError::Unavailable => {
                Failure::Unavailable("this host does not provide ICMP Echo".into())
            }
            PingError::Io(error) => Failure::Io(error),
        };
        NetError::new(OPERATION, action, failure)
    })
}

/// `HOST.Net.Neighbor(address)`.
///
/// # Errors
///
/// No complete entry, or a host without a readable neighbor table.
pub fn neighbor_of(address: Address, run: RunSystemProgram<'_>) -> Result<Address, NetError> {
    super::neighbor(address, run).map_err(|error| {
        let failure = match error {
            NeighborError::NotFound => Failure::NotFound(format!(
                "the neighbor table has no complete entry for {address}"
            )),
            NeighborError::Unsupported => {
                Failure::Unavailable("this host does not expose its neighbor table".into())
            }
        };
        NetError::new(
            "HOST.Net.Neighbor",
            format!("look up the neighbor {address}"),
            failure,
        )
    })
}

/// `HOST.Net.Reverse(address, timeout)`.
///
/// # Errors
///
/// An invalid timeout, no answer in time, no name, or a resolver failure.
pub fn reverse_lookup(address: Address, timeout_ms: i128) -> Result<String, NetError> {
    const OPERATION: &str = "HOST.Net.Reverse";
    let action = format!("find the name of {address}");
    let timeout = checked_timeout(OPERATION, &action, timeout_ms)?;
    super::reverse_timeout(address, timeout).map_err(|error| {
        let failure = match error {
            ReverseError::Timeout => Failure::Timeout(millis(timeout)),
            ReverseError::NotFound => {
                Failure::NotFound(format!("no name is registered for {address}"))
            }
            ReverseError::Limit(maximum) => Failure::Limit(bn_catalog::fill(
                "net",
                "resolve.limit.cause",
                &[("maximum", &maximum)],
            )),
            ReverseError::Io(error) => Failure::Io(error),
        };
        NetError::new(OPERATION, action, failure)
    })
}

/// `HOST.Net.Resolve(host, timeout)`: at most `maximum` addresses, in
/// provider order, without duplicates; none is an empty result.
///
/// # Errors
///
/// An invalid timeout, no answer in time, or a resolver failure.
pub fn resolve_host(
    host: &str,
    timeout_ms: i128,
    maximum: usize,
) -> Result<Vec<Address>, NetError> {
    const OPERATION: &str = "HOST.Net.Resolve";
    let action = format!("resolve \"{host}\"");
    let timeout = checked_timeout(OPERATION, &action, timeout_ms)?;
    match super::resolve_timeout(host, 0, maximum, timeout) {
        Ok(Some(addresses)) => Ok(addresses),
        Ok(None) => Err(NetError::new(
            OPERATION,
            action,
            Failure::Timeout(millis(timeout)),
        )),
        Err(error) => {
            let failure = match error.kind() {
                std::io::ErrorKind::NotFound => Failure::NotFound(bn_catalog::fill(
                    "net",
                    "resolve.not_found.cause",
                    &[("host", &host)],
                )),
                std::io::ErrorKind::InvalidInput => Failure::InvalidArgument(error.to_string()),
                std::io::ErrorKind::QuotaExceeded => Failure::Limit(bn_catalog::fill(
                    "net",
                    "resolve.limit.cause",
                    &[("maximum", &super::LOOKUPS_IN_FLIGHT_MAX)],
                )),
                _ => Failure::Io(error),
            };
            Err(NetError::new(OPERATION, action, failure))
        }
    }
}

/// The position `index` names in a resolver result of `count` addresses
/// (`HOST.Net.Addresses.Get`), on both backends.
///
/// # Errors
///
/// `INVALID_ARGUMENT` for an index outside the result.
pub fn address_index(count: usize, index: i128) -> Result<usize, NetError> {
    usize::try_from(index)
        .ok()
        .filter(|position| *position < count)
        .ok_or_else(|| {
            let rule = if count == 0 {
                bn_catalog::fill("net", "addresses.empty.cause", &[("index", &index)])
            } else {
                bn_catalog::fill(
                    "net",
                    "addresses.index.cause",
                    &[("last", &(count - 1)), ("index", &index)],
                )
            };
            NetError::new(
                "HOST.Net.Addresses.Get",
                format!("get address {index}"),
                Failure::InvalidArgument(rule),
            )
        })
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod tests;
