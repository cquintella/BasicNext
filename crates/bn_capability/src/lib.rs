// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, you can obtain one at http://mozilla.org/MPL/2.0/.

//! The mask passed from compiled programs to the runtime at startup.

#![no_std]

/// Version of the artifact policy mask passed to the runtime ABI.
pub const POLICY_VERSION: u32 = 1;

/// A capability represented in the artifact policy. The discriminants are
/// ABI bit positions and must stay stable for this policy version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Capability {
    Clock = 0,
    Console = 1,
    FileSystem = 2,
    Net = 3,
    LibraryDispatch = 4,
    Random = 5,
    Exec = 6,
    Env = 7,
    Keyboard = 8,
}

impl Capability {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Clock => "HOST.Clock",
            Self::Console => "HOST.Console",
            Self::FileSystem => "HOST.FileSystem",
            Self::Net => "HOST.Net",
            Self::LibraryDispatch => "dispatch",
            Self::Random => "HOST.Random",
            Self::Exec => "HOST.Exec",
            Self::Env => "HOST.Env",
            Self::Keyboard => bn_catalog::keyboard::CAPABILITY,
        }
    }

    #[must_use]
    pub const fn bit(self) -> u64 {
        1 << (self as u8)
    }
}

pub const POLICY_CLOCK: u64 = Capability::Clock.bit();
pub const POLICY_CONSOLE: u64 = Capability::Console.bit();
pub const POLICY_FILESYSTEM: u64 = Capability::FileSystem.bit();
pub const POLICY_NET: u64 = Capability::Net.bit();
pub const POLICY_DISPATCH: u64 = Capability::LibraryDispatch.bit();
pub const POLICY_RANDOM: u64 = Capability::Random.bit();
pub const POLICY_EXEC: u64 = Capability::Exec.bit();
pub const POLICY_ENV: u64 = Capability::Env.bit();
pub const POLICY_KEYBOARD: u64 = Capability::Keyboard.bit();

/// A set containing only capabilities supported by this policy version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapabilitySet(u64);

impl CapabilitySet {
    pub const EMPTY: Self = Self(0);
    pub const ALL: Self = Self(
        POLICY_CLOCK
            | POLICY_CONSOLE
            | POLICY_FILESYSTEM
            | POLICY_NET
            | POLICY_DISPATCH
            | POLICY_RANDOM
            | POLICY_EXEC
            | POLICY_ENV
            | POLICY_KEYBOARD,
    );

    /// Rejects any bit the runtime does not recognize.
    #[must_use]
    pub const fn from_bits(bits: u64) -> Option<Self> {
        if bits & !Self::ALL.0 == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    #[must_use]
    pub const fn with(self, capability: Capability) -> Self {
        Self(self.0 | capability.bit())
    }

    /// Retains the capabilities present in both this set and the mask.
    #[must_use]
    pub const fn intersect_mask(self, mask: u64) -> Self {
        Self(self.0 & mask)
    }

    #[must_use]
    pub const fn contains_mask(self, mask: u64) -> bool {
        self.0 & mask == mask
    }
}
