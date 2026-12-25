//! The table of native network handles (sockets, listeners, streams, UDP
//! packets) of the module copy that runs on this thread. Ids carry a
//! generation (`crate::handle_table_abi`): an id kept after `Close` never reaches
//! a socket opened later in the same slot and answers `Net.CLOSED`, as in
//! `bni`.

use crate::handle_table_abi::{GenerationTable, SLOT_CAPACITY, TAG_MASK_U32};
use crate::net::{TcpListener, TcpStream, UdpPacket, UdpSocket};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub(super) enum Handle {
    TcpStream(TcpStream),
    TcpListener(TcpListener),
    UdpSocket(UdpSocket),
    UdpPacket(HeldPacket),
}

/// A received datagram and the bindings that hold it: the release that reaches
/// 0 frees it.
pub(super) struct HeldPacket {
    pub(super) packet: UdpPacket,
    holders: u32,
}

impl HeldPacket {
    /// A datagram held by the binding that receives it.
    pub(super) const fn new(packet: UdpPacket) -> Self {
        Self { packet, holders: 1 }
    }

    /// One more binding; `false` when the count is full.
    pub(super) fn retain(&mut self) -> bool {
        let next = self.holders.checked_add(1);
        self.holders = next.unwrap_or(self.holders);
        next.is_some()
    }

    /// One binding fewer; `true` when none is left.
    pub(super) const fn release(&mut self) -> bool {
        self.holders = self.holders.saturating_sub(1);
        self.holders == 0
    }
}

static NEXT_COPY_TAG: AtomicU32 = AtomicU32::new(1);

/// The sockets of the module copy that runs on this thread (`bn_copy_abi`):
/// a task's close when the task ends.
struct Sockets(Mutex<GenerationTable<Handle>>);

impl Default for Sockets {
    fn default() -> Self {
        let raw = NEXT_COPY_TAG.fetch_add(1, Ordering::Relaxed);
        let tag = (raw % (TAG_MASK_U32 - 1)) + 1;
        Self(Mutex::new(GenerationTable::new_tagged(tag)))
    }
}

fn table() -> Arc<Sockets> {
    bn_copy_abi::table::<Sockets>()
}

pub(super) fn insert(handle: Handle) -> Result<i64, &'static str> {
    let sockets = table();
    let mut table = sockets
        .0
        .lock()
        .map_err(|_| "network handle table poisoned")?;
    // Process-wide socket quota is tracked in bn_core_net. The table handles
    // task-local slot indexing and generations, holding any handle up to capacity.
    table
        .insert(handle, SLOT_CAPACITY)
        .ok_or("socket handle quota exceeded")
}

/// Closes `id`; a stale or unknown id is `None` (close is idempotent).
pub(super) fn remove(id: i64) -> Result<Option<Handle>, &'static str> {
    let sockets = table();
    let mut table = sockets
        .0
        .lock()
        .map_err(|_| "network handle table poisoned")?;
    Ok(table.remove(id))
}

pub(super) fn with<T>(
    id: i64,
    operation: impl FnOnce(&Handle) -> T,
) -> Result<Option<T>, &'static str> {
    let sockets = table();
    let table = sockets
        .0
        .lock()
        .map_err(|_| "network handle table poisoned")?;
    Ok(table.get(id).map(operation))
}

pub(crate) fn with_mut<T>(
    id: i64,
    operation: impl FnOnce(&mut Handle) -> T,
) -> Result<Option<T>, &'static str> {
    let sockets = table();
    let mut table = sockets
        .0
        .lock()
        .map_err(|_| "network handle table poisoned")?;
    Ok(table.get_mut(id).map(operation))
}

#[cfg(test)]
#[path = "handles_tests.rs"]
mod tests;
