// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::collections::HashMap;

use bn_types::{IntegerType, ModuleId as TypeModuleId, Type};

use super::*;
use std::sync::Arc;

use crate::binding::{BindingTable, HandleBinding};

#[test]
fn core_classify_1_qualified_library_lookup_does_not_leak_across_modules() {
    let mut table = BindingTable::default();
    table.handles.insert(
        "Stream".into(),
        HandleBinding::Arc {
            destructor: "lib_stream_destroy".into(),
        },
    );

    let mut library_bindings = HashMap::new();
    library_bindings.insert(ModuleId(2), Arc::new(table));

    let mut library_modules = HashMap::new();
    library_modules.insert(ModuleId(2), "LibA".into());
    library_modules.insert(ModuleId(3), "LibB".into());

    let module = Module {
        library_modules,
        library_bindings,
        ..Module::default()
    };
    let ctx = ModuleOwnership::new(&module);

    assert_eq!(
        classify(
            &Type::ImportedNamed {
                module: TypeModuleId(2),
                name: "Stream".into(),
            },
            &ctx
        ),
        OwnershipKind::LibraryHandle
    );
    assert_eq!(
        classify(&Type::Named("#2.Stream".into()), &ctx),
        OwnershipKind::LibraryHandle
    );
    assert_eq!(
        classify(
            &Type::ImportedNamed {
                module: TypeModuleId(3),
                name: "Stream".into(),
            },
            &ctx
        ),
        OwnershipKind::None,
        "binding in module #2 must not classify an identically named type in module #3"
    );
    assert_eq!(
        classify(&Type::Named("Stream".into()), &ctx),
        OwnershipKind::None,
        "unadorned local name must not match a foreign library binding"
    );
    assert_eq!(
        classify(&Type::Integer(IntegerType::Int32), &ctx),
        OwnershipKind::None
    );
    assert_eq!(classify(&Type::String, &ctx), OwnershipKind::String);
    assert_eq!(
        classify(
            &Type::Pointer {
                element: Box::new(Type::Integer(IntegerType::Int32)),
                length: bn_types::PointerLength::Dynamic,
            },
            &ctx
        ),
        OwnershipKind::Pointer
    );
    assert_eq!(
        classify(&Type::Named("FS.File".into()), &ctx),
        OwnershipKind::CountedHostHandle
    );
}
