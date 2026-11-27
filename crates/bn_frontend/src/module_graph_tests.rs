// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Unit tests of the module graph loader and its import roots.

use super::{
    BTreeMap, HashMap, Item, Loader, ModuleRoot, PathBuf, RootProvenance, discover_standard_root,
    effective_module_paths, load_with_overlays, load_with_session, source_of,
    spell_diagnostic_text,
};
use crate::frontend_session::FrontendSession;

#[test]
fn loader_reuses_a_module_across_equivalent_path_spellings() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repository = if manifest.join("tests/modules").is_dir() {
        manifest
    } else {
        manifest
            .parent()
            .and_then(|parent| parent.parent())
            .expect("frontend crate lives below the repository root")
            .to_path_buf()
    };
    let graph = repository.join("tests/modules/graph");
    let mut session = FrontendSession::default();
    let standard = ModuleRoot {
        path: repository.join("modules/bn"),
        provenance: RootProvenance::EntryAncestor,
    };
    let roots = effective_module_paths(&graph, &standard, &[]);
    let mut loader = Loader {
        root_directory: graph.clone(),
        states: HashMap::new(),
        modules: Vec::new(),
        session: &mut session,
        overlays: BTreeMap::new(),
        roots: &roots,
        exported_names: HashMap::new(),
        directories: HashMap::new(),
    };
    let first = loader
        .visit(&graph.join("main.bn"), None, None)
        .expect("load module");
    let second = loader
        .visit(&graph.join("./main.bn"), None, None)
        .expect("reuse module");
    assert_eq!(first, second);
}

#[test]
fn bn_home_overrides_ancestor_search_even_when_empty() {
    let scratch = std::env::temp_dir().join(format!("bn-home-{}", std::process::id()));
    let home = scratch.join("home");
    std::fs::create_dir_all(home.join("modules/bn")).expect("home stdlib");
    // Entry lives under a directory that has its own ancestor modules/bn.
    // Created explicitly: Windows resolves `..` before creating, so the
    // `modules/bn` inside the entry path would not exist there.
    std::fs::create_dir_all(scratch.join("hijack/modules/bn")).expect("ancestor stdlib");
    let project = scratch.join("hijack/modules/bn/../../src");
    std::fs::create_dir_all(&project).expect("project dir");
    let root = discover_standard_root(&project, Some(home.clone().into_os_string()));
    assert_eq!(root.provenance, RootProvenance::BnHome);
    assert_eq!(root.path, home.join("modules/bn"));

    let missing = scratch.join("nowhere");
    let root = discover_standard_root(&project, Some(missing.clone().into_os_string()));
    assert_eq!(root.provenance, RootProvenance::BnHome);
    assert_eq!(
        root.path,
        missing.join("modules/bn"),
        "BN_HOME never falls through"
    );

    let root = discover_standard_root(&project, None);
    assert_eq!(root.provenance, RootProvenance::EntryAncestor);
    std::fs::remove_dir_all(&scratch).ok();
}

#[test]
fn effective_roots_keep_first_provenance_for_duplicate_paths() {
    let entry = PathBuf::from("/tmp/bn-roots/app");
    let standard = ModuleRoot {
        path: PathBuf::from("/tmp/bn-roots/modules/bn"),
        provenance: RootProvenance::Cwd,
    };
    let extras = [
        ModuleRoot {
            path: PathBuf::from("/tmp/bn-roots/app"),
            provenance: RootProvenance::CliFlag,
        },
        ModuleRoot {
            path: PathBuf::from("/opt/bn"),
            provenance: RootProvenance::Config,
        },
    ];
    let roots = effective_module_paths(&entry, &standard, &extras);
    let labels: Vec<_> = roots.iter().map(|root| root.provenance.label()).collect();
    assert_eq!(
        labels,
        ["entry-dir", "entry-dir", "cwd-ancestor", "config"],
        "duplicate entry dir from CLI is dropped, keeping entry-dir provenance"
    );
}

#[test]
fn load_with_session_propagates_snapshot_identity_to_module_spans() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repository = if manifest.join("tests/modules").is_dir() {
        manifest
    } else {
        manifest
            .parent()
            .and_then(|parent| parent.parent())
            .expect("frontend crate lives below the repository root")
            .to_path_buf()
    };
    let entry = repository.join("tests/modules/graph/main.bn");
    let mut session = FrontendSession::default();
    let graph = load_with_session(&entry, &mut session).expect("load module graph");
    let root = graph
        .modules
        .iter()
        .find(|module| module.id == graph.root)
        .expect("graph root");
    let snapshot = session
        .snapshot(root.source.source_id)
        .expect("root snapshot");
    assert_eq!(root.source.source_id, snapshot.source);
    assert_eq!(root.source.revision, snapshot.revision);
    let span = match &root.program.items[0] {
        Item::Import { span, .. }
        | Item::Constant { span, .. }
        | Item::Declaration { span, .. } => *span,
    };
    assert_ne!(span.source_id(), crate::source::SourceId::UNKNOWN);
    assert_eq!(span.revision(), snapshot.revision);
}

#[test]
fn imported_type_names_use_the_diagnosing_modules_spelling() {
    let entry = PathBuf::from("/bn-module-spelling/main.bn");
    let library = PathBuf::from("/bn-module-spelling/lib.bn");
    let mut overlays = BTreeMap::new();
    overlays.insert(library.clone(), "EXPORT CONST Answer = 1\n".into());
    overlays.insert(
        entry.clone(),
        "IMPORT lib AS L\nFUNCTION Start() AS VOID\nEND FUNCTION\n".into(),
    );
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load overlays");
    let main = graph
        .modules
        .iter()
        .find(|module| module.id == graph.root)
        .expect("entry module");
    let library_module = graph
        .modules
        .iter()
        .find(|module| module.id != graph.root)
        .expect("imported module");
    let stored = &source_of(&graph, library_module.source.source_id)
        .expect("library source")
        .name;
    // Windows may spell the same path with `\` or `/`.
    assert_eq!(
        std::path::Path::new(stored)
            .components()
            .collect::<Vec<_>>(),
        super::normalize(&library).components().collect::<Vec<_>>()
    );
    let internal = "POINTER TO MODULE#0.Box OR NULL, and #0.Box";
    assert_eq!(
        spell_diagnostic_text(internal, main.source.source_id, &graph),
        "POINTER TO L.Box OR NULL, and L.Box"
    );
    assert_eq!(
        spell_diagnostic_text(internal, library_module.source.source_id, &graph),
        "POINTER TO Box OR NULL, and Box"
    );
    assert_eq!(
        spell_diagnostic_text("a#0.Box HOST.Net", main.source.source_id, &graph),
        "a#0.Box HOST.Net"
    );
}

/// A session parses a file once per revision: loading the same graph again
/// reuses every tree, and changing one file reparses that file only.
#[test]
fn a_session_parses_each_unchanged_file_once() {
    let directory =
        std::env::temp_dir().join(format!("bn-frontend-ast-cache-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("create fixture directory");
    std::fs::write(
        directory.join("Helper.bn"),
        "EXPORT FUNCTION One() AS INTEGER\n    RETURN 1\nEND FUNCTION\n",
    )
    .expect("write module");
    let entry = directory.join("main.bn");
    let text = |value: &str| {
        format!(
            "IMPORT Helper AS Helper\n\nFUNCTION Start() AS INTEGER\n    PRINT Helper.One() + {value}\n    RETURN 0\nEND FUNCTION\n"
        )
    };
    let mut session = FrontendSession::default();
    let mut overlays = BTreeMap::new();
    overlays.insert(entry.clone(), text("1"));
    let first = load_with_overlays(&entry, &mut session, &overlays).expect("first load");
    assert_eq!(first.modules.len(), 2);
    assert_eq!(session.parse_count(), 2);
    load_with_overlays(&entry, &mut session, &overlays).expect("second load");
    assert_eq!(
        session.parse_count(),
        2,
        "an unchanged graph is not reparsed"
    );
    overlays.insert(entry.clone(), text("2"));
    load_with_overlays(&entry, &mut session, &overlays).expect("edited load");
    assert_eq!(session.parse_count(), 3, "only the edited file is reparsed");
    std::fs::remove_dir_all(&directory).expect("remove fixture directory");
}
