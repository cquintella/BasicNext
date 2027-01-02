// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! C ABI for `HOST.Net` addressing: address parsing, ICMP ping, reverse
//! and forward resolution, neighbor lookup, and address collections. The
//! operations are the shared core (`net::addressing`, `net::lookup`); a
//! failure records its `Error` (status 1) for the emitted code to read.
//! Also the address predicates and the `CIDR` parse and containment test.

use super::*;

/// `HOST.Net.Address.Parse`: `out` receives the canonical address text.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_address_parse(text: *const c_char, out: *mut *mut c_char) -> i32 {
    guarded(OnPanic::Fail("member.address.parse", 1), || {
        const OPERATION: &str = "HOST.Net.Address.Parse";
        let parsed = authorized(OPERATION, "parse an IP address")
            .and_then(|()| text_argument(text, OPERATION, "parse an IP address"))
            .and_then(net::parse_address);
        match parsed {
            Ok(address) => {
                write_out(out, c_string(&address.to_string()));
                0
            }
            Err(error) => failed(&error),
        }
    })
}

/// An address argument of `operation`.
fn address_argument(
    pointer: *const c_char,
    operation: &'static str,
    action: &str,
) -> Result<net::Address, NetError> {
    authorized(operation, action)?;
    net::parse_address(text_argument(pointer, operation, action)?)
}

/// `HOST.Net.Ping`: `out` receives the reply address, `out_rtt` the RTT in µs.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_ping(
    address: *const c_char,
    timeout_ms: i32,
    out: *mut *mut c_char,
    out_rtt: *mut i64,
) -> i32 {
    guarded(OnPanic::Fail("member.ping", 1), || {
        write_out(out_rtt, 0);
        let reply = address_argument(address, "HOST.Net.Ping", "ping an address")
            .and_then(|address| net::ping_address(address, timeout_ms.into()));
        match reply {
            Ok(reply) => {
                write_out(out, c_string(&reply.address.to_string()));
                write_out(out_rtt, reply.round_trip_microseconds);
                0
            }
            Err(error) => failed(&error),
        }
    })
}

/// `HOST.Net.Reverse`: `out` receives the host name.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_reverse(
    address: *const c_char,
    timeout_ms: i32,
    out: *mut *mut c_char,
) -> i32 {
    guarded(OnPanic::Fail("member.reverse", 1), || {
        let name = address_argument(address, "HOST.Net.Reverse", "find the name of an address")
            .and_then(|address| net::reverse_lookup(address, timeout_ms.into()));
        match name {
            Ok(name) => {
                write_out(out, c_string(&name));
                0
            }
            Err(error) => failed(&error),
        }
    })
}

/// What a program of the system prints. It starts as one of `HOST.Exec` does, so it
/// holds no socket of this process and ends at the same limits; the policy of
/// `HOST.Exec` is for programs that the Basic Next program chooses, and does not
/// apply.
fn system_program(program: &str, arguments: &[&str]) -> Option<String> {
    let policy = crate::policy::Policy::unrestricted().exec();
    bn_host_exec::run(
        program,
        arguments,
        &policy,
        &bn_os_process::OsProcessControl,
    )
    .ok()
    .map(|output| output.stdout)
}

/// `HOST.Net.Neighbor` of both backends.
///
/// # Errors
///
/// As `bn_core_net::neighbor_of`.
pub fn neighbor_of(address: net::Address) -> Result<net::Address, NetError> {
    net::neighbor_of(address, &system_program)
}

/// `HOST.Net.Neighbor`: `out` receives the neighbor address.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_neighbor(address: *const c_char, out: *mut *mut c_char) -> i32 {
    guarded(OnPanic::Fail("member.neighbor", 1), || {
        let found = address_argument(address, "HOST.Net.Neighbor", "look up a neighbor")
            .and_then(neighbor_of);
        match found {
            Ok(found) => {
                write_out(out, c_string(&found.to_string()));
                0
            }
            Err(error) => failed(&error),
        }
    })
}

/// A resolved address list and the bindings that hold it (a counted handle,
/// like `FS.File`): the release that reaches 0 frees it.
struct HeldAddresses {
    list: AddressesHandle,
    holders: u32,
}

/// The live resolved address lists. An id is generation-checked
/// (`crate::handle_table_abi`) and travels as an opaque pointer: a freed list is
/// never read or freed twice. No ceiling of its own: each list is freed when
/// its last binding ends.
/// The id travels as a pointer, so pointers must hold 64 bits.
#[expect(
    clippy::manual_assert,
    reason = "the pointer-width check panics with its message: as an assert message the text-literal gate would count it"
)]
const _: () = if std::mem::size_of::<*mut std::ffi::c_void>() < std::mem::size_of::<i64>() {
    panic!("an address-list id travels as a pointer, which must hold 64 bits");
};
static ADDRESS_LISTS: std::sync::Mutex<crate::handle_table_abi::GenerationTable<HeldAddresses>> =
    std::sync::Mutex::new(crate::handle_table_abi::GenerationTable::new());

/// Runs `f` on the live list `handle`. A freed or unknown handle is a
/// `USE_AFTER_RELEASE` failure that ends the process.
fn with_addresses<T>(handle: *const std::ffi::c_void, f: impl FnOnce(&AddressesHandle) -> T) -> T {
    let lists = ADDRESS_LISTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    lists.get(handle as i64).map_or_else(
        || crate::arc_abi::abort_use_after_release(),
        |held| f(&held.list),
    )
}

/// `HOST.Net.Resolve`: `out` receives an opaque `AddressesHandle`, freed with
/// `bn_rt_net_addresses_free`. The bound on addresses is the interpreter's
/// (`bn_limits`).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_resolve(
    host: *const c_char,
    timeout_ms: i32,
    out: *mut *mut std::ffi::c_void,
) -> i32 {
    guarded(OnPanic::Fail("member.resolve", 1), || {
        const OPERATION: &str = "HOST.Net.Resolve";
        const ACTION: &str = "resolve a host";
        let addresses = authorized(OPERATION, ACTION)
            .and_then(|()| text_argument(host, OPERATION, ACTION))
            .and_then(|host| {
                net::resolve_host(
                    host,
                    timeout_ms.into(),
                    bn_limits::net_limits().resolved_addresses_max,
                )
            });
        match addresses {
            Ok(addresses) => {
                let stored = ADDRESS_LISTS
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(
                        HeldAddresses {
                            list: AddressesHandle::from_addresses(addresses),
                            holders: 1,
                        },
                        usize::MAX,
                    );
                match stored {
                    Some(id) => {
                        write_out(out, id as *mut std::ffi::c_void);
                        0
                    }
                    None => failed(&net::quota_exceeded(OPERATION, ACTION)),
                }
            }
            Err(error) => failed(&error),
        }
    })
}

/// `HOST.Net.Addresses.Count`; -1 for a null collection, -2 when the
/// execution policy denies `HOST.Net` (re-checked at every call).
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_addresses_count(handle: *const std::ffi::c_void) -> i32 {
    guarded(OnPanic::Fail("member.addresses.count", -2), || {
        if let Err(error) = authorized(
            bn_catalog::modules::OPERATION_NET_ADDRESSES_COUNT,
            "count addresses",
        ) {
            failed(&error);
            return -2;
        }
        if handle.is_null() {
            return -1;
        }
        with_addresses(handle, |list| i32::try_from(list.len()).unwrap_or(i32::MAX))
    })
}

/// `HOST.Net.Addresses.Get`: `out` receives the address at `index`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_addresses_get(
    handle: *const std::ffi::c_void,
    index: i32,
    out: *mut *mut c_char,
) -> i32 {
    guarded(OnPanic::Fail("member.addresses.get", 1), || {
        if let Err(error) = authorized("HOST.Net.Addresses.Get", "get an address") {
            return failed(&error);
        }
        let found = if handle.is_null() {
            crate::net::address_index(0, i128::from(index)).map(|_| None)
        } else {
            with_addresses(handle, |list| {
                crate::net::address_index(list.len(), i128::from(index))
                    .map(|position| list.get(position))
            })
        };
        match found {
            Ok(Some(address)) => {
                write_out(out, c_string(&address.to_string()));
                0
            }
            // The index was checked against the list, so a missing address means
            // no list (a null handle): an empty list's error, which `address_index`
            // always returns for a count of 0.
            Ok(None) => crate::net::address_index(0, i128::from(index))
                .map_or_else(|error| failed(&error), |_| -1),
            Err(error) => failed(&error),
        }
    })
}

#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_addresses_free(handle: *mut std::ffi::c_void) {
    guarded(OnPanic::End, || {
        // One binding fewer; the last one frees the list. A stale id finds nothing.
        if handle.is_null() {
            return 0;
        }
        let id = handle as i64;
        let mut lists = ADDRESS_LISTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let last = lists.get_mut(id).is_some_and(|held| {
            held.holders -= 1;
            held.holders == 0
        });
        if last {
            drop(lists.remove(id));
        }
        0
    });
}

/// One more binding holds the list `handle`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_addresses_retain(handle: *mut std::ffi::c_void) -> i32 {
    guarded(OnPanic::End, || {
        if handle.is_null() {
            return 0;
        }
        let mut lists = ADDRESS_LISTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match lists.get_mut(handle as i64) {
            Some(held) => {
                let Some(next) = held.holders.checked_add(1) else {
                    drop(lists);
                    crate::arc_abi::abort_retain_overflow();
                };
                held.holders = next;
                0
            }
            None => crate::arc_abi::abort_use_after_release(),
        }
    })
}

/// 1 when the canonical address text emitted code holds satisfies
/// `predicate`, else 0 (a text that is not an address satisfies none).
fn address_satisfies(text: *const c_char, predicate: fn(net::Address) -> bool) -> i32 {
    c_str(text)
        .and_then(|text| net::parse_address(text).ok())
        .map_or(0, |address| i32::from(predicate(address)))
}

/// `HOST.Net.Address.IsIPv4`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_address_is_ipv4(text: *const c_char) -> i32 {
    guarded(OnPanic::End, || {
        address_satisfies(text, net::Address::is_ipv4)
    })
}

/// `HOST.Net.Address.IsIPv6`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_address_is_ipv6(text: *const c_char) -> i32 {
    guarded(OnPanic::End, || {
        address_satisfies(text, net::Address::is_ipv6)
    })
}

/// `HOST.Net.Address.IsLoopback`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_address_is_loopback(text: *const c_char) -> i32 {
    guarded(OnPanic::End, || {
        address_satisfies(text, net::Address::is_loopback)
    })
}

/// `HOST.Net.Address.IsPrivate`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_address_is_private(text: *const c_char) -> i32 {
    guarded(OnPanic::End, || {
        address_satisfies(text, net::Address::is_private)
    })
}

/// `HOST.Net.Address.IsLinkLocal`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_address_is_link_local(text: *const c_char) -> i32 {
    guarded(OnPanic::End, || {
        address_satisfies(text, net::Address::is_link_local)
    })
}

/// `HOST.Net.Address.IsMulticast`.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_address_is_multicast(text: *const c_char) -> i32 {
    guarded(OnPanic::End, || {
        address_satisfies(text, net::Address::is_multicast)
    })
}

/// `HOST.Net.CIDR.Parse`: `out_network` receives the canonical network
/// address text, `out_prefix` the prefix length.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_cidr_parse(
    text: *const c_char,
    out_network: *mut *mut c_char,
    out_prefix: *mut i32,
) -> i32 {
    guarded(OnPanic::Fail("member.cidr.parse", 1), || {
        // BN strings are UTF-8; an empty text fails the strict parse.
        let text = c_str(text).unwrap_or_default();
        let action = bn_catalog::fill("net", "cidr.parse.action", &[("text", &text)]);
        let parsed = authorized(bn_catalog::text("net", "member.cidr.parse"), &action)
            .and_then(|()| net::parse_cidr(text));
        match parsed {
            Ok(cidr) => {
                write_out(out_network, c_string(&cidr.network().to_string()));
                write_out(out_prefix, i32::from(cidr.prefix_length()));
                0
            }
            Err(error) => failed(&error),
        }
    })
}

/// `HOST.Net.CIDR.Contains`: 1 when `address` is inside the prefix
/// `network`/`prefix` (the parts of a parsed `CIDR`), else 0.
#[allow(unsafe_code)] // C ABI export.
#[unsafe(no_mangle)]
pub extern "C" fn bn_rt_net_cidr_contains(
    network: *const c_char,
    prefix: i32,
    address: *const c_char,
) -> i32 {
    guarded(OnPanic::End, || {
        let cidr = c_str(network)
            .and_then(|network| net::Cidr::parse(&format!("{network}/{prefix}")).ok());
        let address = c_str(address).and_then(|address| net::parse_address(address).ok());
        match (cidr, address) {
            (Some(cidr), Some(address)) => i32::from(cidr.contains(address)),
            _ => 0,
        }
    })
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;
