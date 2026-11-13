// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `BNLog` `Error.Code` (`language/0.6/bnlog.md` "Errors"), as
//! `modules/bn/BNLog.bn` exports them: generated from the module at build
//! time, so the module is their one source.

include!(concat!(env!("OUT_DIR"), "/module_constants.rs"));

#[cfg(test)]
mod tests {
    /// The codes are exactly the integer constants `BNLog.bn` exports: one
    /// source, nothing added or missing on either side.
    #[test]
    fn the_codes_are_the_module_exports() {
        let module = include_str!("../../../modules/bn/BNLog.bn");
        let exported: Vec<String> = module
            .lines()
            .filter(|line| line.starts_with("EXPORT CONST ") && line.contains(" AS INTEGER = "))
            .map(str::to_owned)
            .collect();
        let generated: Vec<String> = super::ALL
            .iter()
            .map(|(name, value)| format!("EXPORT CONST {name} AS INTEGER = {value}"))
            .collect();
        assert_eq!(exported, generated);
    }
}
