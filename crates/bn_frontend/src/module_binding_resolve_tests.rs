// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;

#[test]
fn constructor_stop_uses_fallible_handle_result() {
    let context = ModuleContext {
        native_handle_classes: BTreeSet::new(),
        structs: BTreeSet::new(),
        host_aliases: BTreeMap::new(),
        module_imports: BTreeMap::new(),
        exported_constants: Vec::new(),
    };
    assert_eq!(
        derive_result_convention(&context, None, true),
        Ok((
            ResultConvention::ValueOrStop(AbiType::Handle),
            String::new()
        ))
    );
}
