// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::Instruction;

/// Ceiling of an instruction on a 64-bit target: a frequent instruction
/// inline, the names and operand lists of a rare and wide one out of line.
/// Lower it when an instruction shrinks; never raise it.
const INSTRUCTION_BYTES: usize = 128;

#[test]
fn an_instruction_stays_within_its_footprint() {
    if cfg!(target_pointer_width = "64") {
        let size = std::mem::size_of::<Instruction>();
        assert!(size <= INSTRUCTION_BYTES, "Instruction is {size} bytes");
    }
}
