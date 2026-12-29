// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use bn_frontend::frontend_session::FrontendSession;
use bn_frontend::module_graph::{load, load_with_overlays};
use bn_frontend::semantic::analyze_modules;

#[test]
fn loads_dependencies_before_the_executable_module() {
    let graph = load(Path::new("tests/modules/graph/main.bn")).expect("load module graph");
    assert_eq!(graph.modules.len(), 2);
    assert!(
        graph.modules[usize::try_from(graph.root.0).expect("root index")]
            .program
            .source_name
            .as_deref()
            .is_some_and(|name| Path::new(name).ends_with("tests/modules/graph/main.bn"))
    );
    assert_eq!(graph.modules[1].imports, vec![graph.modules[0].id]);
}

#[test]
fn user_modules_resolve_beneath_modules_directory() {
    let graph = load(Path::new("tests/modules/user-modules/main.bn"))
        .expect("load user module through modules directory");
    assert!(
        graph
            .modules
            .iter()
            .any(|module| module.path.ends_with("MeuMod.bn"))
    );
}

#[test]
fn import_cycles_are_source_spanned() {
    let error = load(Path::new("tests/modules/cycle/main.bn")).expect_err("cycle must fail");
    assert_eq!(error.diagnostic.code, "IMPORT_CYCLE");
    assert!(Path::new(&error.source.name).ends_with("tests/modules/cycle/A/C.bn"));
}

#[test]
fn missing_module_reports_the_importing_source() {
    let error =
        load(Path::new("tests/modules/missing/main.bn")).expect_err("missing module must fail");
    assert_eq!(error.diagnostic.code, "MODULE_NOT_FOUND");
    assert!(Path::new(&error.source.name).ends_with("tests/modules/missing/main.bn"));
}

#[test]
fn exported_functions_are_available_through_the_import_alias() {
    let graph = load(Path::new("tests/modules/graph/main.bn")).expect("load module graph");
    analyze_modules(&graph).expect("exported function must be callable through its alias");
}

#[test]
fn single_identifier_module_is_called_through_its_alias() {
    let graph = load(Path::new("tests/modules/user-alias/main.bn")).expect("load user module");
    analyze_modules(&graph).expect("Meu.Soma must resolve through the import alias");
}

#[test]
fn official_bn_namespace_resolves_under_bn_directory() {
    let graph = load(Path::new("tests/modules/bn-namespace/main.bn")).expect("load BN module");
    assert!(graph.modules.iter().any(|module| {
        module
            .path
            .file_name()
            .is_some_and(|name| name == "Demo.bn")
            && module
                .path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name == "BN")
    }));
    analyze_modules(&graph).expect("BN.Demo must resolve");
}

#[test]
fn bnmath_exports_come_from_the_module_file() {
    let temp = super::support::TestDir::new("module-exports-from-file").expect("create test dir");
    let bn_dir = temp.path().join("modules/bn");
    fs::create_dir_all(&bn_dir).expect("create modules/bn");
    fs::write(
        bn_dir.join("BNMath.bn"),
        "EXPORT FUNCTION ABS(x AS INTEGER) AS INTEGER\nEND FUNCTION\n",
    )
    .expect("write BNMath.bn");
    fs::write(
        bn_dir.join("BNMath.binding"),
        "binding\t2\narchive\tbn_math\n",
    )
    .expect("write BNMath.binding");
    let main = temp.path().join("main.bn");
    fs::write(
        &main,
        "IMPORT BNMath AS Math\nFUNCTION Start() AS VOID\n    PRINT Math.ABS(-1)\nEND FUNCTION\n",
    )
    .expect("write main.bn");
    let graph = load(&main).expect("load BNMath");
    let models = analyze_modules(&graph).expect("analyze BNMath import");
    assert!(graph.modules.iter().any(|module| {
        module.path.file_stem().is_some_and(|stem| stem == "BNMath") && module.binding.is_some()
    }));
    let _ = models;
}

#[test]
fn bnmath_unknown_export_is_rejected() {
    let temp = super::support::TestDir::new("module-unknown-export").expect("create test dir");
    let bn_dir = temp.path().join("modules/bn");
    fs::create_dir_all(&bn_dir).expect("create modules/bn");
    fs::write(
        bn_dir.join("BNMath.bn"),
        "EXPORT FUNCTION ABS(x AS INTEGER) AS INTEGER\nEND FUNCTION\n",
    )
    .expect("write BNMath.bn");
    fs::write(
        bn_dir.join("BNMath.binding"),
        "binding\t2\narchive\tbn_math\n",
    )
    .expect("write BNMath.binding");
    let main = temp.path().join("main.bn");
    fs::copy("tests/grammar/invalid/bnmath-unknown-export.bn", &main)
        .expect("copy bnmath-unknown-export.bn");
    let graph = load(&main).expect("load unknown BNMath export");
    let error = analyze_modules(&graph).expect_err("unknown BNMath export must fail");
    assert_eq!(error.diagnostic.code, "NAME_NOT_FOUND");
}

#[test]
fn bnmath_api_is_defined_by_its_module_exports() {
    let graph = load(Path::new("tests/modules/bnmath-missing/main.bn"))
        .expect("load reduced BNMath module");
    let error = analyze_modules(&graph).expect_err("missing SQRT export must fail");
    assert_eq!(error.diagnostic.code, "NAME_NOT_FOUND");
    assert!(error.diagnostic.message.contains("SQRT"));
}

#[test]
fn standard_bn_modules_resolve_without_a_hard_coded_name_list() {
    let graph = load(Path::new("tests/modules/bn-standard/main.bn"))
        .expect("load generic standard BN module");
    assert_eq!(graph.modules.len(), 2);
}

#[test]
fn host_net_and_external_web_logging_identities_resolve() {
    let graph =
        load(Path::new("tests/modules/bn-identities/main.bn")).expect("load 0.3 identities");
    analyze_modules(&graph).expect("identities must analyze");
    assert!(graph.modules.iter().any(|module| {
        module
            .path
            .file_stem()
            .is_some_and(|stem| stem == "BNDispatch")
            && module.binding.is_some()
    }));
}

#[test]
fn imported_function_is_not_visible_without_its_alias() {
    let graph = load(Path::new("tests/modules/unqualified/main.bn")).expect("load unqualified");
    let error = analyze_modules(&graph).expect_err("unqualified Soma must fail");
    assert_eq!(error.diagnostic.code, "NAME_NOT_FOUND");
    assert_eq!(error.module, graph.root);
}

#[test]
fn private_declarations_are_not_visible_through_an_import_alias() {
    let graph = load(Path::new("tests/modules/private/main.bn")).expect("load module graph");
    let error = analyze_modules(&graph).expect_err("private declaration must stay private");
    assert_eq!(error.diagnostic.code, "NAME_NOT_FOUND");
    assert_eq!(error.module, graph.root);
}

#[test]
fn imported_modules_cannot_declare_start() {
    let graph = load(Path::new("tests/modules/imported-start/main.bn")).expect("load graph");
    let error = analyze_modules(&graph).expect_err("imported Start must fail");
    assert_eq!(error.diagnostic.code, "IMPORTED_START");
    assert_ne!(error.module, graph.root);
}

#[test]
fn imported_class_identity_constructor_and_members_are_resolved() {
    let graph = load(Path::new("tests/modules/objects/main.bn")).expect("load object graph");
    let models = analyze_modules(&graph).expect("analyze imported class");
    let root = &models[usize::try_from(graph.root.0).expect("root index")];
    assert!(root.symbols.iter().any(|symbol| matches!(
        symbol.ty,
        bn_types::Type::ImportedNamed { ref name, .. } if name == "Box"
    )));
    assert!(root.expressions.iter().any(|expression| {
        expression
            .member_target
            .as_ref()
            .is_some_and(|target| target.module.is_some() && target.name == "CONSTRUCTOR")
    }));
    assert!(root.expressions.iter().any(|expression| {
        expression
            .member_target
            .as_ref()
            .is_some_and(|target| target.module.is_some() && target.name == "Value")
    }));
}

#[test]
fn qualified_imported_interface_is_implemented() {
    let graph = load(Path::new("tests/modules/qualified-interface/main.bn"))
        .expect("load qualified interface graph");
    analyze_modules(&graph).expect("qualified interface implementation must resolve");
}

#[test]
fn imported_interfaces_do_not_match_by_last_name_segment() {
    let graph = load(Path::new(
        "tests/modules/imported-interface-collision/main.bn",
    ))
    .expect("load colliding imported interfaces");
    let error = analyze_modules(&graph).expect_err("different imported interfaces must not upcast");
    assert_eq!(error.diagnostic.code, "TYPE_MISMATCH");
}

#[test]
fn host_main_is_restricted_to_the_executable_module() {
    let graph = load(Path::new("tests/modules/host-scope/main.bn")).expect("load host graph");
    let error = analyze_modules(&graph).expect_err("imported HOST.Main must fail");
    assert_eq!(error.diagnostic.code, "HOST_IMPORT_SCOPE");
    assert_ne!(error.module, graph.root);
}

#[test]
fn host_args_is_restricted_to_the_executable_module() {
    let graph =
        load(Path::new("tests/modules/host-args-scope/main.bn")).expect("load host args graph");
    let error = analyze_modules(&graph).expect_err("imported HOST.Args must fail");
    assert_eq!(error.diagnostic.code, "HOST_START_SCOPE");
    assert_ne!(error.module, graph.root);
}

#[test]
fn qualified_import_prefers_the_export_over_a_nested_module() {
    let graph = load(Path::new("tests/modules/qualified-export/main.bn"))
        .expect("Shapes.Circle resolves to the export of Shapes");
    let root = &graph.modules[usize::try_from(graph.root.0).expect("root index")];
    assert_eq!(root.export_selectors, vec![Some("Circle".to_string())]);
    let imported = &graph.modules[usize::try_from(root.imports[0].0).expect("import index")];
    assert!(
        imported.path.ends_with("Shapes.bn"),
        "{}",
        imported.path.display()
    );
    analyze_modules(&graph).expect("alias C denotes the exported class");
}

#[test]
fn qualified_import_of_a_missing_export_is_a_static_error() {
    let error = load(Path::new("tests/modules/qualified-export/missing/main.bn"))
        .expect_err("NoSuch is neither an export nor a nested module");
    assert_eq!(error.diagnostic.code, "IMPORT_EXPORT_NOT_FOUND");
    assert!(Path::new(&error.source.name).ends_with("missing/main.bn"));
}

#[test]
fn qualified_import_binds_exported_types_only_in_this_release() {
    let graph = load(Path::new(
        "tests/modules/qualified-export/not-a-type/main.bn",
    ))
    .expect("Area is an export, so loading succeeds");
    let error = analyze_modules(&graph).expect_err("a function export is not bindable by name");
    assert_eq!(error.diagnostic.code, "IMPORT_EXPORT_NOT_FOUND");
}

#[test]
fn protected_members_reach_subclasses_in_other_modules_only() {
    let graph = load(Path::new("tests/modules/protected-cross-module/main.bn"))
        .expect("load subclass module");
    analyze_modules(&graph).expect("a subclass in another module may use PROTECTED members");
    let graph = load(Path::new(
        "tests/modules/protected-cross-module/outside/main.bn",
    ))
    .expect("load outside module");
    let error = analyze_modules(&graph).expect_err("Start is outside the hierarchy");
    assert_eq!(error.diagnostic.code, "PROTECTED_ACCESS");
}

/// A module path names its directories and file letter for letter on every
/// platform (0.7.md, "Module names and files"): `IMPORT
/// Lib` does not load `lib.bn`, nor `IMPORT Geo.shape` load `geo/shape.bn`,
/// even where the file system ignores case.
#[test]
fn module_paths_match_file_names_letter_for_letter() {
    load(Path::new("tests/modules/letter-case/exact.bn")).expect("exact names load");
    for entry in ["file_case.bn", "directory_case.bn"] {
        let source = Path::new("tests/modules/letter-case").join(entry);
        let error = load(&source).expect_err("a name that differs in case is not found");
        assert_eq!(error.diagnostic.code, "MODULE_NOT_FOUND", "{entry}");
        let normalized = source.canonicalize().expect("fixture source exists");
        assert_eq!(
            Path::new(&error.source.name)
                .components()
                .collect::<Vec<_>>(),
            normalized.components().collect::<Vec<_>>(),
            "{entry}"
        );
    }
}

#[test]
fn rooted_overlay_paths_resolve_entry_and_import_by_components() {
    let root = PathBuf::from(format!("/bn-s2-overlay-{}/", std::process::id()));
    let entry = root.join("main.bn");
    let library = root.join("lib.bn");
    let overlays = BTreeMap::from([
        (
            entry.clone(),
            "IMPORT lib AS L\nFUNCTION Start() AS VOID\nEND FUNCTION\n".to_owned(),
        ),
        (library, "EXPORT CONST Answer = 1\n".to_owned()),
    ]);
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load rooted overlays");
    let normalized_entry = if entry.is_absolute() {
        entry
    } else {
        std::env::current_dir()
            .expect("working directory")
            .join(entry)
    };
    let normalized_library = normalized_entry
        .parent()
        .expect("entry directory")
        .join("lib.bn");
    let loaded_entry = &graph.modules[usize::try_from(graph.root.0).expect("root index")].path;
    assert_eq!(
        loaded_entry.components().collect::<Vec<_>>(),
        normalized_entry.components().collect::<Vec<_>>()
    );
    let loaded_library = graph
        .modules
        .iter()
        .find(|module| module.id != graph.root)
        .expect("imported module");
    assert_eq!(
        loaded_library.path.components().collect::<Vec<_>>(),
        normalized_library.components().collect::<Vec<_>>()
    );
}
