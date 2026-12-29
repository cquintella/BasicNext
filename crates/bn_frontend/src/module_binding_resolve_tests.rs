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

#[test]
fn region_and_vector_parameters_preserve_abi_kind_and_declared_elements() {
    let source = "\
FUNCTION Mean(values AS FLOAT[]) AS FLOAT
END FUNCTION
FUNCTION CopyFloats(dest AS POINTER TO FLOAT[]) AS VOID OR Error
END FUNCTION
FUNCTION CopyInts(dest AS POINTER TO INTEGER[]) AS VOID OR Error
END FUNCTION
";
    let file = crate::source::SourceFile::new("TestMod.bn", source);
    let tokens = crate::lexer::lex(&file).expect("lex");
    let program = crate::parser::parse(&tokens).expect("parse");

    let raw = bn_ir::binding::BindingTable::parse("binding\t2\nabi\t0\narchive\tbn_test\n")
        .expect("raw descriptor");
    let resolved = resolve_module_binding(&program, raw).expect("resolved descriptor");

    let MemberBinding::Native(mean) = resolved.member("Mean").expect("Mean") else {
        panic!("Mean must be native");
    };
    assert_eq!(mean.parameters, vec![AbiType::Vector]);
    assert_eq!(mean.declared_parameters, vec!["FLOAT".to_owned()]);

    let MemberBinding::Native(copy_floats) = resolved.member("CopyFloats").expect("CopyFloats")
    else {
        panic!("CopyFloats must be native");
    };
    assert_eq!(copy_floats.parameters, vec![AbiType::Region]);
    assert_eq!(copy_floats.declared_parameters, vec!["FLOAT".to_owned()]);

    let MemberBinding::Native(copy_ints) = resolved.member("CopyInts").expect("CopyInts") else {
        panic!("CopyInts must be native");
    };
    assert_eq!(copy_ints.parameters, vec![AbiType::Region]);
    assert_eq!(copy_ints.declared_parameters, vec!["INTEGER".to_owned()]);
}
