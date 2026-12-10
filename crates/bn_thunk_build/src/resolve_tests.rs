// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use super::*;

#[test]
fn constructor_stop_uses_fallible_handle_result() {
    let module = ModuleSource::parse(
        "EXPORT CLASS Widget EXTENDS HOST.NativeHandle\n    PUBLIC FUNCTION CONSTRUCTOR()\nEND CLASS\n",
    )
    .expect("valid native module");
    let signature = module
        .signatures()
        .find_map(|(name, signature)| (name == "Widget.CONSTRUCTOR").then_some(signature))
        .expect("constructor");
    assert_eq!(
        derive_result(&module, signature, true),
        Ok((
            ResultConvention::ValueOrStop(AbiType::Handle),
            String::new()
        ))
    );
}
