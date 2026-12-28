// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The one ARC mechanism of Basic Next (proposal `arc-shared-core-0.6.5`,
//! accepted 2026-10-06): strong counts and liveness for every object, shared
//! by `bni` (this Rust API, one core per interpreter) and `bnc` (the C ABI in
//! `arc_abi`, one core per process). The rules — when to retain and release —
//! live in the validated IR; this core only counts.
//!
//! An object is named by an [`ObjectId`], the slot index and the slot's
//! generation in one `u64`. A weak binding keeps that id: once the object is
//! gone, or its slot holds a newer object (a later generation), the id is no
//! longer [`ArcCore::alive`], so the weak reads `NULL`. The core never reads
//! or writes object memory.

use std::borrow::Cow;
use std::ffi::c_void;
use std::fmt;

#[path = "arc/library_share.rs"]
mod library_share;

use library_share::Holders;
pub use library_share::LibraryShare;

/// Destructor for a library object registered in [`ArcCore`].
pub type LibraryDestructor = extern "C" fn(*mut c_void);

/// An object's identity: slot index (high 32 bits) and generation (low 32
/// bits). Zero is never an id, so a zeroed native slot holds no object.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ObjectId(u64);

impl ObjectId {
    /// The id of slot `index` at `generation` (the interpreter keeps the two
    /// halves in its object handle).
    #[must_use]
    pub const fn from_parts(index: u32, generation: u32) -> Self {
        Self(((index as u64) << 32) | generation as u64)
    }

    /// The slot index, the high half.
    #[must_use]
    pub const fn slot(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// The id as one `u64`, for the C ABI and for weak bindings.
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// The id a `u64` carries, as given by [`ObjectId::bits`].
    #[must_use]
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    fn index(self) -> usize {
        usize::try_from(self.0 >> 32).expect("32-bit slot index fits usize")
    }

    /// The slot's generation, the low half.
    #[must_use]
    pub const fn generation(self) -> u32 {
        // Truncation keeps the low 32 bits, the generation.
        #[allow(clippy::cast_possible_truncation)]
        let generation = self.0 as u32;
        generation
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.index())
    }
}

/// Failure to change the strong count of an object.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArcError {
    /// The id names no live object (already destroyed, or never registered).
    NotAlive(ObjectId),
    /// No new strong references can be acquired during destruction.
    Destroying(ObjectId),
    /// Retaining would overflow the 64-bit strong reference count.
    RetainOverflow(ObjectId),
    /// The 32-bit slot table has no remaining capacity for a new object.
    SlotsExhausted,
}

impl fmt::Display for ArcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAlive(id) => write!(f, "ARC operation on object {id}, which is not alive"),
            Self::Destroying(id) => write!(
                f,
                "{}",
                bn_catalog::fill(
                    "memory",
                    "msg.arc_retain_during_destruction",
                    &[("object", &id.to_string())],
                )
            ),
            Self::RetainOverflow(id) => f.write_str(&bn_catalog::fill(
                "memory",
                "arc.retain_overflow",
                &[("id", &id)],
            )),
            Self::SlotsExhausted => f.write_str(bn_catalog::text("memory", "arc.slots_exhausted")),
        }
    }
}

/// One live object, as debugging tools show it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObjectInfo {
    pub id: ObjectId,
    pub class: String,
    pub strong: u64,
}

#[derive(Clone, Debug)]
enum SlotKind {
    Object,
    Library {
        destructor: Option<LibraryDestructor>,
        /// The cores and shares that hold the payload; the last one ends it.
        holders: Holders,
        /// Optional 16-byte `[cls_ptr, core_id]` heap box allocated by `bnc`
        /// so a `HOST.NativeHandle` carries the same object header as a BN
        /// `CLASS` (one box per `ObjectId`, zero when unboxed).
        box_address: u64,
        /// Compiled class-name constant recorded when `box_address` is set.
        box_class: Option<String>,
    },
}

#[derive(Clone, Debug)]
struct Slot {
    generation: u32,
    /// Zero when the slot holds no live object.
    strong: u64,
    /// The last strong reference is gone and the destructor chain runs: the
    /// count is frozen and weak bindings already read `NULL`, until
    /// [`ArcCore::finish_destroy`].
    destroying: bool,
    class: Cow<'static, str>,
    /// The object's address in `bnc` (zero in `bni`), or the library payload
    /// pointer for [`SlotKind::Library`], an opaque number the core never
    /// dereferences.
    address: u64,
    kind: SlotKind,
}

/// The source position of an ownership operation (its IR span), for the
/// `BN_ARC_TRACE` lines: `line:column`, which both backends know.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Site {
    pub line: u32,
    pub column: u32,
}

impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// Strong counts and liveness for every object of one program run.
#[derive(Clone, Debug)]
pub struct ArcCore {
    slots: Vec<Slot>,
    free: Vec<u32>,
    /// `BN_ARC_TRACE`: write each operation to standard error.
    trace: bool,
    /// The generation of a slot's first object: 1 in `bni`; distinct per
    /// core in `bnc`, so an id from another module copy's core does not
    /// name a live object here.
    first_generation: u32,
    /// Inclusive upper bound of generations issued by this core. Once a slot
    /// reaches `max_generation` and is destroyed, it is retired permanently so
    /// generations never wrap around or cross into another core's partition.
    max_generation: u32,
    /// Maximum number of slots this core may allocate.
    max_slots: usize,
}

impl Default for ArcCore {
    fn default() -> Self {
        Self::new()
    }
}

impl ArcCore {
    /// An empty core (no live object), not tracing.
    #[must_use]
    pub const fn new() -> Self {
        Self::with_generation_range(1, u32::MAX)
    }

    /// An empty core whose slots start at `generation` (never zero, so no
    /// id is zero) and retire at `max_generation`.
    #[must_use]
    pub(crate) const fn with_generation_range(generation: u32, max_generation: u32) -> Self {
        let first = if generation == 0 { 1 } else { generation };
        let max = if max_generation < first {
            first
        } else {
            max_generation
        };
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            trace: false,
            first_generation: first,
            max_generation: max,
            max_slots: u32::MAX as usize,
        }
    }

    #[cfg(test)]
    pub(crate) const fn with_max_slots(mut self, max_slots: usize) -> Self {
        self.max_slots = max_slots;
        self
    }

    #[cfg(test)]
    pub(crate) fn set_strong_for_test(&mut self, id: ObjectId, strong: u64) {
        if let Ok(slot) = self.slot(id) {
            slot.strong = strong;
        }
    }

    const fn owns_generation(&self, generation: u32) -> bool {
        generation >= self.first_generation && generation <= self.max_generation
    }

    /// Turns the `BN_ARC_TRACE` lines on or off.
    pub const fn set_trace(&mut self, trace: bool) {
        self.trace = trace;
    }

    /// Writes one trace line when tracing (the same text on both backends).
    /// The check stays inline: it runs on every retain and release.
    #[inline]
    fn trace(&self, event: &str, id: ObjectId, at: Site) {
        if self.trace {
            self.write_trace(event, id, at);
        }
    }

    #[cold]
    #[inline(never)]
    fn write_trace(&self, event: &str, id: ObjectId, at: Site) {
        let slot = &self.slots[id.index()];
        let line = trace_line(event, &slot.class, id, slot.strong, at);
        crate::trap_abi::write_report(&line);
    }

    /// Records a new object of `class` at `address` (zero when the backend
    /// has none, as `bni`) with one strong reference.
    ///
    /// # Panics
    ///
    /// When 2^32 objects are alive at once, the most a slot index holds.
    pub fn register(&mut self, class: &str, address: u64, at: Site) -> ObjectId {
        self.try_register(class, address, at)
            .expect("fewer than 2^32 live objects")
    }

    /// Fallible version of [`ArcCore::register`]: returns [`ArcError::SlotsExhausted`]
    /// instead of panicking when the slot table has no remaining capacity.
    ///
    /// # Errors
    ///
    /// [`ArcError::SlotsExhausted`] when no slot can be allocated.
    pub fn try_register(
        &mut self,
        class: &str,
        address: u64,
        at: Site,
    ) -> Result<ObjectId, ArcError> {
        self.try_register_slot(Cow::Owned(class.to_owned()), address, SlotKind::Object, at)
    }

    /// Records a new object with a borrowed class name (no heap allocation).
    pub(crate) fn try_register_borrowed(
        &mut self,
        class: Cow<'static, str>,
        address: u64,
        at: Site,
    ) -> Result<ObjectId, ArcError> {
        self.try_register_slot(class, address, SlotKind::Object, at)
    }

    /// Records a new library object of `class` with `payload` and `destructor`.
    ///
    /// # Panics
    ///
    /// When 2^32 objects are alive at once, the most a slot index holds.
    pub fn register_library(
        &mut self,
        class: Cow<'static, str>,
        payload: u64,
        destructor: Option<LibraryDestructor>,
        at: Site,
    ) -> ObjectId {
        self.try_register_library(class, payload, destructor, at)
            .expect("fewer than 2^32 live objects")
    }

    /// Fallible version of [`ArcCore::register_library`].
    ///
    /// # Errors
    ///
    /// [`ArcError::SlotsExhausted`] when no slot can be allocated.
    pub fn try_register_library(
        &mut self,
        class: Cow<'static, str>,
        payload: u64,
        destructor: Option<LibraryDestructor>,
        at: Site,
    ) -> Result<ObjectId, ArcError> {
        self.try_register_slot(
            class,
            payload,
            SlotKind::Library {
                destructor,
                holders: Holders::first(),
                box_address: 0,
                box_class: None,
            },
            at,
        )
    }

    fn try_register_slot(
        &mut self,
        class: Cow<'static, str>,
        address: u64,
        kind: SlotKind,
        at: Site,
    ) -> Result<ObjectId, ArcError> {
        let id = if let Some(index) = self.free.pop() {
            let slot_index = usize::try_from(index).map_err(|_| ArcError::SlotsExhausted)?;
            let slot = &mut self.slots[slot_index];
            slot.strong = 1;
            slot.destroying = false;
            slot.address = address;
            slot.class = class;
            slot.kind = kind;
            ObjectId::from_parts(index, slot.generation)
        } else {
            if self.slots.len() >= self.max_slots {
                return Err(ArcError::SlotsExhausted);
            }
            let Ok(index) = u32::try_from(self.slots.len()) else {
                return Err(ArcError::SlotsExhausted);
            };
            self.slots.push(Slot {
                generation: self.first_generation,
                strong: 1,
                destroying: false,
                class,
                address,
                kind,
            });
            ObjectId::from_parts(index, self.first_generation)
        };
        self.trace("new", id, at);
        Ok(id)
    }

    /// Resolves a live library handle of `class` to its payload address.
    #[must_use]
    pub fn resolve_library(&self, id: ObjectId, class: &str) -> Option<u64> {
        if !self.owns_generation(id.generation()) {
            return None;
        }
        let slot = self.slots.get(id.index())?;
        if slot.generation == id.generation()
            && slot.strong > 0
            && matches!(slot.kind, SlotKind::Library { .. })
            && slot.class == class
        {
            Some(slot.address)
        } else {
            None
        }
    }

    /// Whether `id` names a live library handle (`HOST.NativeHandle`) owned by
    /// this core, as opposed to zero, a released slot, or a Basic Next `CLASS`.
    #[must_use]
    pub fn is_live_library_handle(&self, id: ObjectId) -> bool {
        if !self.owns_generation(id.generation()) {
            return false;
        }
        self.slots.get(id.index()).is_some_and(|slot| {
            slot.generation == id.generation()
                && slot.strong > 0
                && matches!(slot.kind, SlotKind::Library { .. })
        })
    }

    /// Gives up this core's hold of a library object being destroyed, once per
    /// object: its payload, and the destructor to run on it, `None` while
    /// another core or a [`LibraryShare`] still holds the payload.
    #[must_use]
    pub fn end_library_object(&self, id: ObjectId) -> Option<(Option<LibraryDestructor>, u64)> {
        self.end_library_object_with_box(id)
            .map(|(destructor, payload, _)| (destructor, payload))
    }

    /// [`ArcCore::end_library_object`], with the box of the object:
    /// `(destructor, payload, box_address)`.
    #[must_use]
    pub(crate) fn end_library_object_with_box(
        &self,
        id: ObjectId,
    ) -> Option<(Option<LibraryDestructor>, u64, u64)> {
        if !self.owns_generation(id.generation()) {
            return None;
        }
        let slot = self.slots.get(id.index())?;
        if slot.generation == id.generation()
            && let SlotKind::Library {
                destructor,
                holders,
                box_address,
                ..
            } = &slot.kind
        {
            let destructor = holders.leave().then_some(*destructor).flatten();
            Some((destructor, slot.address, *box_address))
        } else {
            None
        }
    }

    /// Returns the heap box address (`0` when not yet boxed) of a live library
    /// handle whose registered class (or already-recorded box class) matches
    /// `class`, or `None` when `id` is not a live library slot of that class.
    #[must_use]
    pub(crate) fn library_box_for_class(&self, id: ObjectId, class: &str) -> Option<u64> {
        if !self.owns_generation(id.generation()) {
            return None;
        }
        let slot = self.slots.get(id.index())?;
        if slot.generation == id.generation()
            && slot.strong > 0
            && let SlotKind::Library {
                box_address,
                ref box_class,
                ..
            } = slot.kind
        {
            let matches = if box_address != 0 {
                box_class.as_deref() == Some(class)
            } else {
                library_box_class_matches(&slot.class, class)
            };
            matches.then_some(box_address)
        } else {
            None
        }
    }

    /// Associates a compiled 16-byte object-header box with a live library slot.
    pub(crate) fn set_library_box(
        &mut self,
        id: ObjectId,
        new_box_address: u64,
        new_box_class: String,
    ) -> Result<(), ArcError> {
        let slot = self.slot(id)?;
        if let SlotKind::Library {
            box_address,
            box_class,
            ..
        } = &mut slot.kind
        {
            *box_address = new_box_address;
            *box_class = Some(new_box_class);
            Ok(())
        } else {
            Err(ArcError::NotAlive(id))
        }
    }

    /// Every live library object, for end-of-program leak checks.
    #[must_use]
    pub fn live_library_objects(&self) -> Vec<ObjectInfo> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.strong > 0 && matches!(slot.kind, SlotKind::Library { .. }))
            .map(|(index, slot)| ObjectInfo {
                id: ObjectId::from_parts(slot_number(index), slot.generation),
                class: slot.class.clone().into_owned(),
                strong: slot.strong,
            })
            .collect()
    }

    /// The addresses of the objects still alive: what a task's module copy
    /// holds when its program ends (`0.7.md`, "Isolation and conformance"),
    /// for `bnc` to free with no `DESTRUCTOR`, as `bni` drops the copy's
    /// core. An object in the middle of its destruction (count zero) is left
    /// to the destruction, which frees it.
    #[must_use]
    pub(crate) fn live_addresses(&self) -> Vec<u64> {
        self.slots
            .iter()
            .filter(|slot| slot.strong > 0 && matches!(slot.kind, SlotKind::Object))
            .map(|slot| slot.address)
            .collect()
    }

    /// Adds one strong reference to every object still alive and returns their
    /// addresses: while a finished copy releases what they hold, none is
    /// destroyed.
    pub(crate) fn hold_live_objects(&mut self) -> Vec<u64> {
        let live = |slot: &&mut Slot| slot.strong > 0 && matches!(slot.kind, SlotKind::Object);
        self.slots
            .iter_mut()
            .filter(live)
            .map(|slot| {
                slot.strong = slot.strong.saturating_add(1);
                slot.address
            })
            .collect()
    }

    /// Drains `(destructor, address)` for every still-live library object so a
    /// finished task's module copy can destroy what it held (for example in
    /// `STATIC` fields) when the copy ends.
    #[must_use]
    pub fn drain_live_library_objects(&mut self) -> Vec<(Option<LibraryDestructor>, u64)> {
        self.drain_live_library_objects_with_boxes()
            .into_iter()
            .map(|(destructor, payload, _)| (destructor, payload))
            .collect()
    }

    /// Drains `(destructor, payload, box_address)` for every still-live library
    /// object so a finished task's module copy destroys payloads and frees any
    /// compiled header boxes.
    #[must_use]
    pub(crate) fn drain_live_library_objects_with_boxes(
        &mut self,
    ) -> Vec<(Option<LibraryDestructor>, u64, u64)> {
        self.slots
            .iter_mut()
            .filter_map(|slot| {
                if slot.strong > 0
                    && let SlotKind::Library {
                        destructor,
                        holders,
                        box_address,
                        ..
                    } = &slot.kind
                {
                    let destructor = holders.leave().then_some(*destructor).flatten();
                    slot.strong = 0;
                    Some((destructor, slot.address, *box_address))
                } else {
                    None
                }
            })
            .collect()
    }

    /// The slot of a live object, or of one whose destructor is running.
    fn slot(&mut self, id: ObjectId) -> Result<&mut Slot, ArcError> {
        if !self.owns_generation(id.generation()) {
            return Err(ArcError::NotAlive(id));
        }
        self.slots
            .get_mut(id.index())
            .filter(|slot| {
                slot.generation == id.generation() && (slot.strong > 0 || slot.destroying)
            })
            .ok_or(ArcError::NotAlive(id))
    }

    /// One more strong reference to `id`; returns the new count.
    ///
    /// # Errors
    ///
    /// [`ArcError::NotAlive`] for a stale id, [`ArcError::Destroying`] once
    /// its last reference has started destruction, or [`ArcError::RetainOverflow`]
    /// when the strong count would overflow `u64::MAX`.
    pub fn retain(&mut self, id: ObjectId, at: Site) -> Result<u64, ArcError> {
        let slot = self.slot(id)?;
        if slot.destroying {
            // A borrowed destructor receiver remains usable. A successful
            // retain would let an owning store outlive that borrow.
            return Err(ArcError::Destroying(id));
        }
        let Some(strong) = slot.strong.checked_add(1) else {
            return Err(ArcError::RetainOverflow(id));
        };
        slot.strong = strong;
        self.trace("retain", id, at);
        Ok(strong)
    }

    /// One strong reference fewer; `Ok(true)` when it was the last: the
    /// object is now being destroyed (weak bindings read `NULL`, the count is
    /// frozen) and the caller runs its destruction, then
    /// [`ArcCore::finish_destroy`]. A release while the destructor runs does
    /// nothing.
    ///
    /// # Errors
    ///
    /// [`ArcError::NotAlive`] when `id` is not a live object.
    pub fn release(&mut self, id: ObjectId, at: Site) -> Result<bool, ArcError> {
        let slot = self.slot(id)?;
        if slot.destroying {
            return Ok(false);
        }
        slot.strong -= 1;
        let last = slot.strong == 0;
        slot.destroying = last;
        self.trace("release", id, at);
        if last {
            self.trace("destroy", id, at);
        }
        Ok(last)
    }

    /// Ends the destruction of `id`: its slot is free for a later object,
    /// with a new generation, so no id of this object is ever alive again.
    ///
    /// # Errors
    ///
    /// [`ArcError::NotAlive`] when `id` is not being destroyed.
    ///
    /// # Panics
    ///
    /// Never for an id this core issued: its index fits 32 bits.
    pub fn finish_destroy(&mut self, id: ObjectId) -> Result<(), ArcError> {
        let max_generation = self.max_generation;
        let slot = self.slot(id)?;
        if !slot.destroying {
            return Err(ArcError::NotAlive(id));
        }
        slot.destroying = false;
        slot.class = Cow::Borrowed("");
        slot.address = 0;
        slot.kind = SlotKind::Object;
        if slot.generation < max_generation {
            slot.generation += 1;
            self.free.push(slot_number(id.index()));
        } else {
            // Permanently retire the slot so generations never wrap around or
            // collide with another core's partition.
            slot.generation = 0;
        }
        Ok(())
    }

    /// Whether `id` still names a live object (a weak binding reads it).
    #[must_use]
    pub fn alive(&self, id: ObjectId) -> bool {
        self.owns_generation(id.generation())
            && self
                .slots
                .get(id.index())
                .is_some_and(|slot| slot.generation == id.generation() && slot.strong > 0)
    }

    /// The address registered for `id` while it is alive, else zero: what a
    /// weak binding reads (`NULL` once the object is gone, or its slot holds
    /// a newer object). For a library handle, returns its compiled header box
    /// address (never the raw native payload pointer).
    #[must_use]
    pub fn address(&self, id: ObjectId) -> u64 {
        if !self.alive(id) {
            return 0;
        }
        let slot = &self.slots[id.index()];
        match slot.kind {
            SlotKind::Object => slot.address,
            SlotKind::Library { box_address, .. } => box_address,
        }
    }

    /// The live object `id` names, for debugging tools.
    #[must_use]
    pub fn info(&self, id: ObjectId) -> Option<ObjectInfo> {
        self.alive(id).then(|| {
            let slot = &self.slots[id.index()];
            ObjectInfo {
                id,
                class: slot.class.clone().into_owned(),
                strong: slot.strong,
            }
        })
    }

    /// Every live object, by id, for debugging tools.
    ///
    /// # Panics
    ///
    /// Never: [`ArcCore::register`] keeps every slot index within 32 bits.
    #[must_use]
    pub fn snapshot(&self) -> Vec<ObjectInfo> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.strong > 0)
            .map(|(index, slot)| ObjectInfo {
                id: ObjectId::from_parts(slot_number(index), slot.generation),
                class: slot.class.clone().into_owned(),
                strong: slot.strong,
            })
            .collect()
    }
}

/// Whether a requested box class constant (`#<id>.<Class>` or `<Module>.<Class>`)
/// matches the provider-registered class name (`<Module>.<Class>` or `#<id>.<Class>`).
fn library_box_class_matches(registered: &str, requested: &str) -> bool {
    if registered == requested {
        return true;
    }
    if let Some(rest) = requested.strip_prefix('#')
        && let Some((id_str, base)) = rest.split_once('.')
        && !id_str.is_empty()
        && id_str.bytes().all(|byte| byte.is_ascii_digit())
        && !base.is_empty()
    {
        if registered.starts_with('#') {
            return false;
        }
        let registered_base = registered.rsplit('.').next().unwrap_or(registered);
        return registered_base == base;
    }
    false
}

/// A slot index as the 32-bit half of an [`ObjectId`].
///
/// # Panics
///
/// Never for a slot of a core: [`ArcCore::register`] keeps every index
/// within 32 bits.
fn slot_number(index: usize) -> u32 {
    u32::try_from(index).expect("slot index fits u32")
}

/// The `BN_ARC_TRACE` line for one event (`retain`, `release`, `destroy`),
/// the same text on both backends.
#[must_use]
pub(crate) fn trace_line(event: &str, class: &str, id: ObjectId, strong: u64, at: Site) -> String {
    format!("arc {event} {class}{id} strong={strong} at {at}")
}

/// Whether `BN_ARC_TRACE` asks for the trace (any non-empty value but `0`).
#[must_use]
pub fn trace_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

#[cfg(test)]
#[path = "arc_tests.rs"]
mod tests;
