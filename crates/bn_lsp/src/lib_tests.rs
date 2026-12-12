use std::collections::HashMap;

use super::{completion::completion_items, lsp_range, word_prefix};
use bn_diag::Diagnostic;
use bn_source::{Position, Revision, SourceFile, SourceId, Span};

/// Unit tests run with the crate directory as cwd; fixtures and the stdlib
/// live at the workspace root.
const WORKSPACE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn cursor(text: &str, needle: &str, nth: usize) -> super::Position {
    let mut seen = 0usize;
    for (line_index, line) in text.lines().enumerate() {
        if let Some(column) = line.find(needle) {
            if seen == nth {
                return super::Position::new(
                    u32::try_from(line_index).unwrap_or(u32::MAX),
                    u32::try_from(column).unwrap_or(u32::MAX),
                );
            }
            seen += 1;
        }
    }
    panic!("missing {needle} occurrence {nth}");
}

fn line_of(text: &str, needle: &str, nth: usize) -> u32 {
    text.lines()
        .enumerate()
        .filter(|(_, line)| line.contains(needle))
        .nth(nth)
        .map_or_else(
            || panic!("missing {needle}"),
            |(index, _)| u32::try_from(index).unwrap_or(u32::MAX),
        )
}

struct Fixture {
    directory: std::path::PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("basicnext-lsp-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("create fixture directory");
        Self { directory }
    }

    fn write(&self, relative: &str, text: &str) -> std::path::PathBuf {
        let path = self.directory.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create fixture parent");
        }
        std::fs::write(&path, text).expect("write fixture");
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn documents_for(files: &[(&std::path::PathBuf, &str)]) -> HashMap<String, SourceFile> {
    files
        .iter()
        .map(|(path, text)| {
            let uri = super::file_uri::path_to_file_uri(path);
            (uri.clone(), SourceFile::new(uri, (*text).to_string()))
        })
        .collect()
}

fn analyze_fixture(
    entry: &std::path::Path,
    documents: &HashMap<String, SourceFile>,
) -> super::diagnostics::OpenAnalysis {
    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    super::diagnostics::analyze_documents(entry, documents, &mut session)
}

fn same_file(uri: &super::Uri, path: &std::path::Path) -> bool {
    let Some(from_uri) = super::file_uri::file_uri_to_path(uri.as_str()) else {
        return false;
    };
    from_uri.canonicalize().ok().as_deref() == path.canonicalize().ok().as_deref()
}

#[test]
fn spans_are_zero_based_at_the_protocol_boundary() {
    let range = lsp_range(3, 4, 3, 9);
    assert_eq!(range.start.line, 2);
    assert_eq!(range.start.character, 3);
    assert_eq!(range.end.character, 8);
}

#[test]
fn registered_diagnostics_reach_lsp_with_catalog_prose() {
    let diagnostic = Diagnostic {
        code: "E0100",
        message: "expected AS".into(),
        span: Span {
            start: Position {
                source_id: SourceId(1),
                revision: Revision(1),
                offset: 0,
                line: 1,
                column: 1,
            },
            end: Position {
                source_id: SourceId(1),
                revision: Revision(1),
                offset: 3,
                line: 1,
                column: 4,
            },
        },
        structured: None,
    };
    let uri: super::Uri = "file:///main.bn".parse().expect("URI");
    let rendered = super::to_lsp(&diagnostic, &uri);
    assert_eq!(rendered.severity, Some(super::DiagnosticSeverity::ERROR));
    assert_eq!(
        rendered.code,
        Some(super::NumberOrString::String("E0100".into()))
    );
    assert!(rendered.message.starts_with("Syntax error: expected AS"));
}

#[test]
fn warning_diagnostics_reach_lsp_with_warning_severity() {
    let span = Span {
        start: Position {
            source_id: SourceId(1),
            revision: Revision(1),
            offset: 0,
            line: 2,
            column: 5,
        },
        end: Position {
            source_id: SourceId(1),
            revision: Revision(1),
            offset: 5,
            line: 2,
            column: 10,
        },
    };
    let diagnostic = Diagnostic::structured(
        bn_diag::DiagId::UNREACHABLE_CODE,
        vec![(
            "context".into(),
            "statement follows a terminating path".into(),
        )],
        vec![bn_diag::Label {
            span,
            style: bn_diag::LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("structured warning");
    let uri: super::Uri = "file:///main.bn".parse().expect("URI");
    let rendered = super::to_lsp(&diagnostic, &uri);
    assert_eq!(rendered.severity, Some(super::DiagnosticSeverity::WARNING));
    assert_eq!(
        rendered.code,
        Some(super::NumberOrString::String("UNREACHABLE_CODE".into()))
    );
    assert!(
        rendered
            .message
            .starts_with("Unreachable code: This code is unreachable")
    );
}

#[test]
fn completion_prefix_uses_the_requested_line_and_utf8_chars() {
    let source = SourceFile::new("test.bn", "LET valor AS INTEGER\nPRI");
    assert_eq!(word_prefix(&source, super::Position::new(1, 3)), "PRI");
}

fn labels(source: &str, line: u32, character: u32) -> Vec<String> {
    let uri = "file:///test.bn";
    let file = SourceFile::new(uri, source);
    let documents = HashMap::from([(uri.into(), file)]);
    completion_items(
        documents.get(uri).expect("fixture"),
        super::Position::new(line, character),
        &documents,
        None,
    )
    .into_iter()
    .map(|item| item.label)
    .collect()
}

#[test]
fn completion_filters_keywords_by_prefix() {
    let items = labels("PRI", 0, 3);
    assert!(items.contains(&"PRINT".into()), "{items:?}");
    assert!(items.contains(&"PRIVATE".into()), "{items:?}");
    assert!(!items.contains(&"LET".into()), "{items:?}");
}

#[test]
fn completion_lists_host_capabilities_after_a_dot() {
    let items = labels("PRINT HOST.", 0, 11);
    assert!(items.contains(&"Clock".into()), "{items:?}");
    assert!(items.contains(&"Console".into()), "{items:?}");
    assert!(items.contains(&"Env".into()), "{items:?}");
    assert!(items.contains(&"Config".into()), "{items:?}");
    assert!(items.contains(&"NativeHandle".into()), "{items:?}");
    assert!(!items.contains(&"PRINT".into()), "{items:?}");
}

#[test]
fn completion_lists_console_members_on_an_import_alias() {
    let source = "IMPORT HOST.Console AS CON\nFUNCTION Start() AS VOID\nCON.Cl\nEND FUNCTION\n";
    let items = labels(source, 2, 6);
    assert!(items.contains(&"Cls".into()), "{items:?}");
    assert!(!items.contains(&"Beep".into()), "{items:?}");
}

/// Member completion comes from the frontend's HOST catalog, so it lists what
/// type checking accepts (`TCPStream` members were missing from the old
/// hand-written table).
#[test]
fn completion_lists_host_members_from_the_frontend_catalog() {
    let source =
        "IMPORT HOST.FileSystem AS FS\nFUNCTION Start() AS VOID\nFS.File.Read\nEND FUNCTION\n";
    let items = labels(source, 2, 12);
    for member in ["ReadAll", "ReadBytes", "ReadLine"] {
        assert!(items.contains(&member.into()), "{items:?}");
    }
    assert!(!items.contains(&"Write".into()), "{items:?}");
    let source =
        "IMPORT HOST.Net AS Net\nFUNCTION Start() AS VOID\nNet.TCPStream.Set\nEND FUNCTION\n";
    let items = labels(source, 2, 17);
    assert!(items.contains(&"SetTimeouts".into()), "{items:?}");
}

/// The 0.6.12 `HOST.FileSystem` members and codes come from the same table.
#[test]
fn completion_lists_the_directory_members_and_codes() {
    let source = "IMPORT HOST.FileSystem AS FS\nFUNCTION Start() AS VOID\nFS.\nEND FUNCTION\n";
    let items = labels(source, 2, 3);
    for member in [
        "GetCurrentDirectory",
        "SetCurrentDirectory",
        "CreateDirectory",
        "RemoveDirectory",
        "IsDirectory",
        "OpenNew",
        "Copy",
        "Move",
        "IS_NOT_DIRECTORY",
        "DIRECTORY_NOT_EMPTY",
        "ALREADY_EXISTS",
    ] {
        assert!(items.contains(&member.into()), "{member}: {items:?}");
    }
}

#[test]
fn completion_lists_local_functions() {
    let source = "FUNCTION Add(a AS INTEGER, b AS INTEGER) AS INTEGER\nRETURN a + b\nEND FUNCTION\nFUNCTION Start() AS VOID\nAd\nEND FUNCTION\n";
    let items = labels(source, 4, 2);
    assert!(items.contains(&"Add".into()), "{items:?}");
}

#[test]
fn completion_lists_library_exports_on_alias() {
    let fixture = Fixture::new("completion-alias");
    let _module = fixture.write(
        "modules/bn/TestMath.bn",
        "EXPORT FUNCTION ABS(value AS FLOAT) AS FLOAT\nRETURN value\nEND FUNCTION\n",
    );
    let source = "IMPORT TestMath AS Math\nFUNCTION Start() AS VOID\nMath.AB\nEND FUNCTION\n";
    let path = fixture.write("test.bn", source);
    let uri = super::file_uri::path_to_file_uri(&path);
    let file = SourceFile::new(uri.clone(), source);
    let documents = HashMap::from([(uri.clone(), file)]);
    let items = completion_items(
        documents.get(&uri).expect("fixture"),
        super::Position::new(2, 7),
        &documents,
        None,
    )
    .into_iter()
    .map(|item| item.label)
    .collect::<Vec<_>>();
    assert!(items.contains(&"ABS".into()), "{items:?}");
}

#[test]
fn references_of_one_binding_include_the_declaration_and_can_omit_it() {
    let source = "\
FUNCTION Start() AS INTEGER\n\
    LET value AS INTEGER = 1\n\
    RETURN value\n\
END FUNCTION\n";
    let fixture = Fixture::new("references");
    let path = fixture.write("main.bn", source);
    let documents = documents_for(&[(&path, source)]);
    let uri = super::file_uri::path_to_file_uri(&path);
    let analysis = analyze_fixture(&path, &documents);
    let at = cursor(source, "value", 1);
    let locations = analysis.navigation.references(&uri, at, true);
    assert!(
        locations.len() >= 2,
        "{locations:?} diagnostics {:?}",
        analysis.diagnostics
    );
    assert!(
        locations
            .iter()
            .any(|location| location.range.start.line == line_of(source, "LET value", 0))
    );
    assert!(
        locations
            .iter()
            .any(|location| location.range.start.line == line_of(source, "RETURN value", 0))
    );
    let uses = analysis.navigation.references(&uri, at, false);
    assert!(!uses.is_empty(), "{uses:?}");
    assert!(
        uses.iter()
            .all(|location| location.range.start.line == line_of(source, "RETURN value", 0))
    );
}

#[test]
fn definition_of_a_function_name_uses_its_declaration_span() {
    let source = "\
FUNCTION Value() AS INTEGER\n\
    RETURN 1\n\
END FUNCTION\n";
    let fixture = Fixture::new("function-name");
    let path = fixture.write("main.bn", source);
    let documents = documents_for(&[(&path, source)]);
    let uri = super::file_uri::path_to_file_uri(&path);
    let analysis = analyze_fixture(&path, &documents);
    let locations = analysis
        .navigation
        .definition(&uri, cursor(source, "Value", 0));
    assert_eq!(
        locations.len(),
        1,
        "{locations:?} {:?}",
        analysis.diagnostics
    );
    assert_eq!(locations[0].range.start.line, 0);
}

#[test]
fn definition_of_an_imported_function_follows_that_module() {
    let main = "\
IMPORT Module AS Module\n\
FUNCTION Start() AS INTEGER\n\
    RETURN Module.Value()\n\
END FUNCTION\n";
    let module = "\
EXPORT FUNCTION Value() AS INTEGER\n\
    RETURN 1\n\
END FUNCTION\n";
    let decoy = "\
EXPORT FUNCTION Value() AS INTEGER\n\
    RETURN 0\n\
END FUNCTION\n";
    let fixture = Fixture::new("import-open");
    let main_path = fixture.write("main.bn", main);
    let module_path = fixture.write("Module.bn", module);
    let decoy_path = fixture.write("Decoy.bn", decoy);
    let documents = documents_for(&[
        (&main_path, main),
        (&module_path, module),
        (&decoy_path, decoy),
    ]);
    let uri = super::file_uri::path_to_file_uri(&main_path);
    let analysis = analyze_fixture(&main_path, &documents);
    let locations = analysis
        .navigation
        .definition(&uri, cursor(main, "Value()", 0));
    assert_eq!(
        locations.len(),
        1,
        "{locations:?} diagnostics {:?}",
        analysis.diagnostics
    );
    assert!(
        same_file(&locations[0].uri, &module_path),
        "{:?}",
        locations[0].uri
    );
}

#[test]
fn definition_loads_an_imported_module_that_is_not_open() {
    let main = "\
IMPORT Module AS Module\n\
FUNCTION Start() AS INTEGER\n\
    RETURN Module.Value()\n\
END FUNCTION\n";
    let module = "\
EXPORT FUNCTION Value() AS INTEGER\n\
    RETURN 1\n\
END FUNCTION\n";
    let fixture = Fixture::new("import-disk");
    let main_path = fixture.write("main.bn", main);
    fixture.write("Module.bn", module);
    let module_path = fixture.directory.join("Module.bn");
    let documents = documents_for(&[(&main_path, main)]);
    let uri = super::file_uri::path_to_file_uri(&main_path);
    let analysis = analyze_fixture(&main_path, &documents);
    let locations = analysis
        .navigation
        .definition(&uri, cursor(main, "Value()", 0));
    assert_eq!(
        locations.len(),
        1,
        "{locations:?} {:?}",
        analysis.diagnostics
    );
    assert!(
        same_file(&locations[0].uri, &module_path),
        "{:?}",
        locations[0].uri
    );
}

#[test]
fn diagnostics_use_unsaved_imported_sources_and_the_shared_validated_pipeline() {
    let suffix = std::process::id();
    let directory = std::path::PathBuf::from(format!("/tmp/basicnext-lsp-graph-{suffix}"));
    std::fs::create_dir_all(&directory).expect("create fixture directory");
    let main_path = directory.join("main.bn");
    let module_path = directory.join("Module.bn");
    std::fs::write(
        &main_path,
        "IMPORT Module AS Module\nFUNCTION Start() AS INTEGER\nRETURN Module.Value()\nEND FUNCTION\n",
    )
    .expect("write main fixture");
    std::fs::write(
        &module_path,
        "FUNCTION Value() AS INTEGER\nRETURN 1\nEND FUNCTION\n",
    )
    .expect("write module fixture");
    let main_uri: super::Uri = super::file_uri::path_to_file_uri(&main_path)
        .parse()
        .expect("main URI");
    let module_uri: super::Uri = super::file_uri::path_to_file_uri(&module_path)
        .parse()
        .expect("module URI");
    let mut documents = HashMap::from([
        (
            main_uri.to_string(),
            SourceFile::new(
                main_uri.to_string(),
                "IMPORT Module AS Module\nFUNCTION Start() AS INTEGER\nRETURN Module.Value()\nEND FUNCTION\n",
            ),
        ),
        (
            module_uri.to_string(),
            SourceFile::new(
                module_uri.to_string(),
                "EXPORT FUNCTION Value() AS STRING\nRETURN \"changed\"\nEND FUNCTION\n",
            ),
        ),
    ]);
    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    let diagnostics = super::graph_diagnostics(&main_uri, &documents, &mut session);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].code,
        Some(super::NumberOrString::String("TYPE_MISMATCH".into()))
    );
    documents.insert(
        module_uri.to_string(),
        SourceFile::new(
            module_uri.to_string(),
            "EXPORT FUNCTION Value() AS INTEGER\nRETURN \"bad\"\nEND FUNCTION\n",
        ),
    );
    let module_diagnostics = super::graph_diagnostics(&module_uri, &documents, &mut session);
    assert_eq!(module_diagnostics.len(), 1);
    assert_eq!(
        module_diagnostics[0].code,
        Some(super::NumberOrString::String("TYPE_MISMATCH".into()))
    );
    documents.insert(
        module_uri.to_string(),
        SourceFile::new(
            module_uri.to_string(),
            "EXPORT FUNCTION Value() AS INTEGER\nRETURN 1\nEND FUNCTION\n",
        ),
    );
    assert!(super::graph_diagnostics(&main_uri, &documents, &mut session).is_empty());
}

#[test]
fn lsp_problems_equivalent_to_cli_check_on_shared_fixture() {
    let path = std::path::PathBuf::from(WORKSPACE)
        .join("tests/grammar/invalid/cross-type-equality.bn")
        .canonicalize()
        .expect("canonical path for fixture");
    let text = std::fs::read_to_string(&path).expect("read fixture text");
    let uri: super::Uri = super::file_uri::path_to_file_uri(&path)
        .parse()
        .expect("fixture URI");
    let documents = HashMap::from([(
        uri.to_string(),
        SourceFile::new(uri.to_string(), text.clone()),
    )]);
    let mut session = bn_frontend::frontend_session::FrontendSession::default();
    let lsp_diags = super::graph_diagnostics(&uri, &documents, &mut session);
    assert_eq!(
        lsp_diags.len(),
        1,
        "LSP should produce exactly 1 diagnostic"
    );
    let lsp_code = match &lsp_diags[0].code {
        Some(super::NumberOrString::String(s)) => s.as_str(),
        _ => "",
    };
    assert_eq!(lsp_code, "TYPE_MISMATCH");

    // Verify against the CLI pipeline (load_with_session -> analyze_modules_with_warnings -> lower_graph_validated)
    let mut cli_session = bn_frontend::frontend_session::FrontendSession::default();
    let graph = bn_frontend::module_graph::load_with_session(&path, &mut cli_session)
        .expect("module graph");
    let analysis_err = bn_frontend::semantic::analyze_modules_with_warnings(&graph)
        .expect_err("semantic analysis must fail");
    assert_eq!(analysis_err.diagnostic.code, "TYPE_MISMATCH");
    assert_eq!(
        analysis_err.diagnostic.span.start.line,
        lsp_diags[0].range.start.line as usize + 1
    );
    assert_eq!(
        analysis_err.diagnostic.span.start.column,
        lsp_diags[0].range.start.character as usize + 1
    );
}

#[test]
fn same_name_bindings_in_two_functions_do_not_share_a_definition() {
    let source = "\
FUNCTION Start() AS INTEGER\n\
    LET value AS INTEGER = 1\n\
    RETURN value\n\
END FUNCTION\n\
FUNCTION Other() AS INTEGER\n\
    LET value AS INTEGER = 2\n\
    RETURN value\n\
END FUNCTION\n";
    let fixture = Fixture::new("homonym");
    let path = fixture.write("main.bn", source);
    let documents = documents_for(&[(&path, source)]);
    let uri = super::file_uri::path_to_file_uri(&path);
    let analysis = analyze_fixture(&path, &documents);
    let locations = analysis
        .navigation
        .definition(&uri, cursor(source, "value", 3));
    assert_eq!(
        locations.len(),
        1,
        "{locations:?} {:?}",
        analysis.diagnostics
    );
    assert_eq!(
        locations[0].range.start.line,
        line_of(source, "LET value", 1)
    );
    let references = analysis
        .navigation
        .references(&uri, cursor(source, "value", 3), true);
    assert!(references.len() >= 2, "{references:?}");
    assert!(references.iter().all(|location| {
        let line = location.range.start.line;
        line == line_of(source, "LET value", 1) || line == line_of(source, "RETURN value", 1)
    }));
}

#[test]
fn hover_reports_the_resolved_type_name() {
    let source = "\
FUNCTION Start() AS INTEGER\n\
    LET value AS INTEGER = 1\n\
    RETURN value\n\
END FUNCTION\n";
    let fixture = Fixture::new("hover");
    let path = fixture.write("main.bn", source);
    let documents = documents_for(&[(&path, source)]);
    let uri = super::file_uri::path_to_file_uri(&path);
    let analysis = analyze_fixture(&path, &documents);
    let hover = analysis
        .navigation
        .hover(&uri, cursor(source, "value", 1))
        .expect("hover");
    assert!(hover.contains("value"), "{hover}");
    assert!(
        hover.contains("INTEGER") || hover.contains("INT32"),
        "{hover}"
    );
    assert!(!hover.contains("Basic Next"), "{hover}");
}

#[test]
fn navigation_is_empty_when_analysis_has_no_model() {
    let source = "\
FUNCTION Start() AS INTEGER\n\
    RETURN missing\n\
END FUNCTION\n";
    let fixture = Fixture::new("unresolved");
    let path = fixture.write("main.bn", source);
    let documents = documents_for(&[(&path, source)]);
    let uri = super::file_uri::path_to_file_uri(&path);
    let analysis = analyze_fixture(&path, &documents);
    assert!(
        analysis.diagnostics.values().any(|items| !items.is_empty()),
        "{:?}",
        analysis.diagnostics
    );
    assert!(
        analysis
            .navigation
            .definition(&uri, cursor(source, "missing", 0))
            .is_empty()
    );
    assert!(
        analysis
            .navigation
            .hover(&uri, cursor(source, "missing", 0))
            .is_none()
    );
}

#[test]
fn definition_resolves_nested_module_and_relative_paths() {
    let main = "\
IMPORT nested.Child AS Child\n\
FUNCTION Start() AS INTEGER\n\
    RETURN Child.Compute()\n\
END FUNCTION\n";
    let child = "\
EXPORT FUNCTION Compute() AS INTEGER\n\
    RETURN 42\n\
END FUNCTION\n";
    let fixture = Fixture::new("nested");
    let main_path = fixture.write("main.bn", main);
    let child_path = fixture.write("nested/Child.bn", child);
    let documents = documents_for(&[(&main_path, main)]);
    let uri = super::file_uri::path_to_file_uri(&main_path);
    let analysis = analyze_fixture(&main_path, &documents);
    let locations = analysis
        .navigation
        .definition(&uri, cursor(main, "Compute()", 0));
    assert_eq!(
        locations.len(),
        1,
        "{locations:?} {:?}",
        analysis.diagnostics
    );
    assert!(
        same_file(&locations[0].uri, &child_path),
        "{:?}",
        locations[0].uri
    );
}

#[test]
fn lsp_folding_uses_ast_statement_and_declaration_spans() {
    let source_text = "FUNCTION Calc(x AS INTEGER) AS INTEGER\n    IF x > 0 THEN\n        RETURN x\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    let source = SourceFile::new("calc.bn", source_text);
    let ranges = super::folding::compute_folding_ranges(&source);
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].start_line, 0);
    assert_eq!(ranges[0].end_line, 5);
    assert_eq!(ranges[1].start_line, 1);
    assert_eq!(ranges[1].end_line, 3);
}

#[test]
fn unsupported_methods_respond_with_protocol_not_implemented() {
    let request = lsp_server::Request::new(
        1.into(),
        "textDocument/formatting".into(),
        serde_json::Value::Null,
    );
    let mut dispatcher = super::Dispatcher::new(super::EditorSession::default());
    let res = dispatcher.request(request);
    assert_eq!(res.id, 1.into());
    assert_eq!(res.response_result.expect_err("refused").code, -32601);
}

#[test]
fn diagnostics_and_spans_with_emojis_use_utf16_offsets() {
    let source = SourceFile::new("emoji.bn", "LET 🚀 = 1\n");
    let span = bn_source::Span {
        start: bn_source::Position {
            source_id: source.source_id,
            revision: source.revision,
            offset: 0,
            line: 1,
            column: 5, // on '🚀'
        },
        end: bn_source::Position {
            source_id: source.source_id,
            revision: source.revision,
            offset: 8,
            line: 1,
            column: 6, // after '🚀'
        },
    };
    let range = super::position::span_to_lsp_range(&source, span);
    // In UTF-16, 'LET ' is 4 units; '🚀' is 2 units (surrogate pair)
    assert_eq!(range.start.character, 4);
    assert_eq!(range.end.character, 6);
}

#[test]
fn completion_lists_class_and_variable_members_after_a_dot() {
    let source = "CLASS Person\n    PUBLIC name AS STRING\n    PUBLIC FUNCTION Greet() AS VOID\n    END FUNCTION\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\nFUNCTION Start() AS INTEGER\n    LET p AS Person = NEW Person()\n    RETURN 0\nEND FUNCTION\n";
    let (start1, items1) = super::completion::complete_interactive("p.", 2, Some(source), None);
    assert_eq!(start1, 2);
    assert!(items1.contains(&"name".to_string()), "{items1:?}");
    assert!(items1.contains(&"Greet".to_string()), "{items1:?}");

    let (start2, items2) =
        super::completion::complete_interactive("Person.", 7, Some(source), None);
    assert_eq!(start2, 7);
    assert!(items2.contains(&"name".to_string()), "{items2:?}");
    assert!(items2.contains(&"Greet".to_string()), "{items2:?}");
}

#[test]
fn document_symbols_of_an_incomplete_buffer_are_empty_not_an_error() {
    for text in [
        "FUNCTION Start(",
        "FUNCTION Start() AS INTEGER\n    PRINT (",
        "\"unterminated",
    ] {
        let source = SourceFile::new("typing.bn", text);
        assert!(super::document_symbols(&source).is_empty(), "{text:?}");
    }
    let source = SourceFile::new(
        "ok.bn",
        "FUNCTION Start() AS INTEGER\n    RETURN 0\nEND FUNCTION\n",
    );
    assert_eq!(super::document_symbols(&source).len(), 1);
}

#[test]
fn a_header_line_past_its_ceiling_is_refused_without_buffering_it() {
    let long = format!(
        "X-Pad: {}\r\n\r\n",
        "a".repeat(super::MAX_HEADER_LINE_BYTES * 4)
    );
    let mut input = std::io::Cursor::new(long.into_bytes());
    let error = super::read_bounded_message(&mut input).expect_err("refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let consumed = usize::try_from(input.position()).expect("position");
    assert!(
        consumed <= super::MAX_HEADER_LINE_BYTES + 1,
        "read {consumed} bytes of one header line"
    );
}

#[test]
fn a_framed_message_under_the_ceilings_is_read() {
    let body = r#"{"jsonrpc":"2.0","method":"exit"}"#;
    let framed = format!("Content-Length: {}\r\n\r\n{body}", body.len());
    let mut input = std::io::Cursor::new(framed.into_bytes());
    assert!(
        super::read_bounded_message(&mut input)
            .expect("read")
            .is_some()
    );
}

#[test]
fn import_completion_lists_the_modules_of_bn_home_and_beside_the_document() {
    let fixture = Fixture::new("import-roots");
    fixture.write(
        "home/share/bn/modules/bn/Alpha.bn",
        "EXPORT CONST A AS INTEGER = 1\n",
    );
    fixture.write("project/Local.bn", "EXPORT CONST L AS INTEGER = 1\n");
    let entry = fixture.write("project/main.bn", "IMPORT \n");
    // A `modules/bn` folder above the document must not win over BN_HOME.
    fixture.write("modules/bn/Stray.bn", "EXPORT CONST S AS INTEGER = 1\n");
    let home = fixture.directory.join("home");
    let names = super::completion::importable_module_names(&entry, Some(home.into_os_string()));
    assert_eq!(names, ["Alpha", "Local"]);
}

#[test]
fn queued_changes_use_the_latest_text_without_crossing_a_request() {
    use lsp_server::{Connection, Message, Notification, Request};
    use serde_json::json;

    let fixture = Fixture::new("queued-changes");
    let path = fixture.write("main.bn", "");
    let uri = super::file_uri::path_to_file_uri(&path);
    let change = |version| Notification {
        method: "textDocument/didChange".into(),
        params: json!({
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": format!("FUNCTION Start() AS VOID\nPRINT {version}\nEND FUNCTION\n")}]
        }),
    };
    let (server, client) = Connection::memory();
    for message in [
        Message::Notification(change(2)),
        Message::Request(Request {
            id: 1.into(),
            method: "textDocument/hover".into(),
            params: json!({}),
        }),
        Message::Notification(change(3)),
    ] {
        client.sender.send(message).expect("queue message");
    }
    let (batch, next) = super::queued_changes(&server, change(1));
    assert_eq!(
        batch.len(),
        2,
        "the change queued before the request joins the batch"
    );
    assert!(matches!(next, Some(Message::Request(_))));
    assert!(matches!(
        server.receiver.try_recv(),
        Ok(Message::Notification(_))
    ));
    let mut dispatcher = super::Dispatcher::new(super::EditorSession::default());
    let super::Handled::Publish(published) = dispatcher.changes(batch).expect("apply edit batch")
    else {
        panic!("a change batch publishes diagnostics");
    };
    assert!(
        published
            .iter()
            .any(|notification| notification.params["uri"] == uri.as_str()),
        "the edited document's diagnostics are published"
    );
    let session = dispatcher.session();
    assert!(
        session
            .document(&uri)
            .expect("edited document")
            .text
            .contains("PRINT 2")
    );
    assert_eq!(
        session.path(&uri).expect("edited path"),
        &path.canonicalize().expect("real fixture path")
    );
}

/// Closing a document drops from the cache the modules no open document
/// reaches, and keeps a module another open document still imports, also
/// when that document is not the one analyzed last.
#[test]
fn did_close_drops_unreachable_modules() {
    let fixture = Fixture::new("did-close");
    let shared = "EXPORT FUNCTION Value() AS INTEGER\n    RETURN 1\nEND FUNCTION\n";
    let importer = "IMPORT Shared AS Shared\n\nFUNCTION Start() AS INTEGER\n    RETURN Shared.Value()\nEND FUNCTION\n";
    let alone = "FUNCTION Start() AS VOID\n    PRINT 1\nEND FUNCTION\n";
    let a = fixture.write("a.bn", importer);
    let b = fixture.write("Shared.bn", shared);
    let d = fixture.write("d.bn", alone);
    let e = fixture.write("e.bn", importer);
    let source = |path: &std::path::Path| {
        let path = path.canonicalize().expect("real path");
        SourceFile::new(path.display().to_string(), "").source_id
    };
    let uri = |path: &std::path::Path| -> super::Uri {
        super::file_uri::path_to_file_uri(path)
            .parse()
            .expect("file URI")
    };
    let mut session = super::EditorSession::default();
    // As `didOpen` does: each opened document is analyzed in turn.
    for (path, text) in [(&a, importer), (&e, importer), (&d, alone)] {
        session.open(uri(path), text.to_owned()).expect("open");
    }
    let held =
        |session: &super::EditorSession| [&a, &b, &d, &e].map(|path| session.holds(source(path)));
    assert_eq!(
        held(&session),
        [true; 4],
        "every open document and its import"
    );
    let published = session.close(&uri(&a)).expect("close");
    assert_eq!(
        published.first(),
        Some(&(uri(&a), Vec::new())),
        "closing a document first clears its diagnostics"
    );
    // E is still open and imports the shared module: it stays, though D is
    // the document analyzed.
    assert_eq!(held(&session), [false, true, true, true]);
    session.close(&uri(&e)).expect("close");
    // Only D is open: neither the shared module nor E is held any more.
    assert_eq!(held(&session), [false, false, true, false]);
    // Closing the last document resets the session.
    let published = session.close(&uri(&d)).expect("close");
    assert_eq!(published, vec![(uri(&d), Vec::new())]);
    assert_eq!(held(&session), [false; 4]);
    assert!(session.document(uri(&d).as_str()).is_none());
}

#[test]
fn the_lifecycle_refuses_requests_after_shutdown_and_sets_the_exit_status() {
    use lsp_server::{Notification, Request};

    let request =
        |id: i32, method: &str| Request::new(id.into(), method.into(), serde_json::Value::Null);
    let exit = || Notification::new("exit".into(), serde_json::Value::Null);

    let mut dispatcher = super::Dispatcher::new(super::EditorSession::default());
    assert_eq!(dispatcher.lifecycle(), super::dispatch::Lifecycle::Running);
    let Ok(super::Handled::Exit(code)) = dispatcher.notification(exit()) else {
        panic!("exit ends the session");
    };
    assert_eq!(
        code,
        std::process::ExitCode::FAILURE,
        "exit before shutdown"
    );

    let answer = dispatcher.request(request(1, "shutdown"));
    assert_eq!(
        answer.response_result.expect("shutdown answers"),
        serde_json::Value::Null
    );
    assert_eq!(dispatcher.lifecycle(), super::dispatch::Lifecycle::ShutDown);
    for (id, method) in [
        (2, "textDocument/hover"),
        (3, "shutdown"),
        (4, "textDocument/formatting"),
    ] {
        let refused = dispatcher.request(request(id, method));
        assert_eq!(refused.id, id.into());
        assert_eq!(
            refused.response_result.expect_err("refused").code,
            -32600,
            "{method} after shutdown"
        );
    }
    let open = Notification::new(
        "textDocument/didOpen".into(),
        serde_json::json!({"textDocument": {"uri": "file:///late.bn", "languageId": "basicnext", "version": 1, "text": ""}}),
    );
    let Ok(super::Handled::Publish(published)) = dispatcher.notification(open) else {
        panic!("a notification after shutdown is ignored");
    };
    assert!(published.is_empty());
    assert!(dispatcher.session().document("file:///late.bn").is_none());
    let Ok(super::Handled::Exit(code)) = dispatcher.notification(exit()) else {
        panic!("exit ends the session");
    };
    assert_eq!(code, std::process::ExitCode::SUCCESS, "exit after shutdown");
}

#[test]
fn a_request_with_params_that_do_not_decode_answers_invalid_params() {
    let mut dispatcher = super::Dispatcher::new(super::EditorSession::default());
    let answer = dispatcher.request(lsp_server::Request::new(
        7.into(),
        "textDocument/hover".into(),
        serde_json::json!({}),
    ));
    assert_eq!(answer.id, 7.into());
    assert_eq!(answer.response_result.expect_err("refused").code, -32602);
    assert_eq!(dispatcher.lifecycle(), super::dispatch::Lifecycle::Running);
}

/// The `InvalidParams` message names the method only: it never echoes the
/// client's value back, whatever its size.
#[test]
fn invalid_params_do_not_echo_the_client_value() {
    let echoed = "x".repeat(64 * 1024);
    let mut dispatcher = super::Dispatcher::new(super::EditorSession::default());
    let answer = dispatcher.request(lsp_server::Request::new(
        8.into(),
        "textDocument/hover".into(),
        serde_json::json!({"textDocument": echoed, "position": {"line": 0, "character": 0}}),
    ));
    let error = answer.response_result.expect_err("refused");
    assert_eq!(error.code, -32602);
    assert!(
        !error.message.contains("xxxx"),
        "the message echoes the client's value: {} bytes",
        error.message.len()
    );
    assert!(error.message.contains("textDocument/hover"));
}
