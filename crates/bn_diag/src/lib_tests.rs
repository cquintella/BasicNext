// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Unit tests of the diagnostic registry, catalog and sink.

/// One line per registered identity: `code\tfluent_id\tseverity\tschema`.
/// Frozen before the registry refactor; the refactor
/// must reproduce it byte for byte.
fn registry_dump() -> String {
    let mut lines: Vec<String> = super::DiagId::all()
        .map(|id| {
            let schema = id
                .argument_schema()
                .iter()
                .map(|spec| format!("{}:{:?}", spec.name, spec.kind))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{}\t{}\t{:?}\t{}",
                id.code(),
                id.fluent_id(),
                id.severity(),
                schema
            )
        })
        .collect();
    lines.sort();
    lines.join("\n") + "\n"
}

#[test]
#[ignore = "writes the golden; run once on the pre-refactor code"]
fn dump_registry_golden() {
    std::fs::write(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/registry-golden.tsv"),
        registry_dump(),
    )
    .expect("write golden");
}

/// Gate: every diagnostic explains itself — a
/// specific title, a cause, and a help line — so the rustc-style
/// renderer never prints a bare message; and its message does not repeat
/// the title the renderer already prints.
#[test]
fn catalog_rows_have_title_cause_and_help() {
    let shard = [
        include_str!("../../../share/bn/diagnostics/en-US/lex.ftl"),
        include_str!("../../../share/bn/diagnostics/en-US/parse.ftl"),
        include_str!("../../../share/bn/diagnostics/en-US/sem.ftl"),
        include_str!("../../../share/bn/diagnostics/en-US/runtime.ftl"),
        include_str!("../../../share/bn/diagnostics/en-US/build.ftl"),
        include_str!("../../../share/bn/diagnostics/en-US/lsp.ftl"),
    ]
    .join("\n");
    let mut failures = Vec::new();
    let mut entry: Option<(String, String, Vec<&str>)> = None;
    let mut check = |entry: Option<(String, String, Vec<&str>)>| {
        let Some((id, message, attributes)) = entry else {
            return;
        };
        // The renderer prints `title: message`; a message that starts with
        // its own title would print it twice.
        if let Some(title) = attributes
            .iter()
            .find_map(|line| line.strip_prefix(".title = "))
            && message.starts_with(&format!("{title}: "))
        {
            failures.push(format!("{id}: message repeats its title"));
        }
        let has = |name: &str| {
            attributes
                .iter()
                .any(|line| line.starts_with(&format!(".{name} =")))
        };
        if !has("cause") || !has("help") {
            failures.push(format!("{id}: missing .cause or .help"));
        }
        if attributes.contains(&".title = Runtime or toolchain diagnostic") {
            failures.push(format!("{id}: generic title"));
        }
    };
    for line in shard.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(attribute) = line.strip_prefix("    ") {
            if let Some((_, _, attributes)) = entry.as_mut() {
                attributes.push(attribute.trim());
            }
        } else {
            check(entry.take());
            let (id, message) = line.split_once(" = ").unwrap_or((line, ""));
            entry = Some((id.to_string(), message.to_string(), Vec::new()));
        }
    }
    check(entry);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn registry_matches_pre_refactor_golden() {
    let golden = include_str!("../tests/registry-golden.tsv");
    assert_eq!(
        registry_dump(),
        golden,
        "registry identity drifted from golden"
    );
}

/// Registry ↔ catalog ↔ schema exhaustiveness gate.
/// Replaces the Python emit-site inventory: adding a diagnostic is one
/// registry row plus one `.ftl` entry, and any drift fails here.
#[test]
fn registry_catalog_and_schema_are_mutually_exhaustive() {
    let catalog = super::Catalog::embedded_en_us().expect("embedded catalog");
    // (a) every registry row has a catalog entry whose code matches;
    // (b) every `{$arg}` used by that entry is declared in the schema.
    for id in DiagId::all() {
        let entry = catalog
            .entries
            .get(&id)
            .unwrap_or_else(|| panic!("no catalog entry for {}", id.code()));
        assert_eq!(entry.code, id.code());
        super::catalog::validate_catalog_entry(entry)
            .unwrap_or_else(|error| panic!("{}: {error}", id.code()));
    }
    // (c) no orphans in either direction.
    assert_eq!(catalog.len(), DiagId::all().count());
    let codes: std::collections::HashSet<_> = DiagId::all().map(DiagId::code).collect();
    assert_eq!(
        codes.len(),
        DiagId::all().count(),
        "duplicate machine code in registry"
    );
}

#[test]
fn gate_rejects_orphan_catalog_entry() {
    let shard =
        "NOT_A_REGISTERED_CODE = boom\n    .title = Boom\n    .code = NOT_A_REGISTERED_CODE\n";
    let error = Catalog::from_ftl(shard).expect_err("orphan catalog entry must fail");
    assert!(error.contains("unknown Fluent diagnostic id"), "{error}");
}

#[test]
fn gate_rejects_registry_row_without_catalog_entry() {
    // A shard that covers exactly one identity leaves every other row orphaned.
    let shard = "DIVISION_BY_ZERO = Division by zero in {$operation}.\n    .title = Division by zero\n    .code = DIVISION_BY_ZERO\n";
    let error = Catalog::from_ftl(shard).expect_err("uncovered registry row must fail");
    assert!(error.contains("missing catalog entry for"), "{error}");
}

#[test]
fn gate_rejects_template_argument_outside_schema() {
    let shard = "DIVISION_BY_ZERO = Division by zero in {$operation} at {$bogus}.\n    .title = Division by zero\n    .code = DIVISION_BY_ZERO\n";
    let error = Catalog::from_ftl(shard).expect_err("argument outside schema must fail");
    assert!(
        error.contains("unknown catalog argument for DIVISION_BY_ZERO: bogus"),
        "{error}"
    );
}

#[test]
fn every_code_round_trips_through_from_code() {
    for id in super::DiagId::all() {
        assert_eq!(
            super::DiagId::from_code(id.code()),
            Some(id),
            "{}",
            id.code()
        );
        assert_eq!(
            super::DiagId::from_fluent_id(id.fluent_id()),
            Some(id),
            "{}",
            id.fluent_id()
        );
    }
}

use bn_source::{Position, Revision, SourceId, Span};

use bn_source::SourceFile;

use super::{
    Catalog, DiagId, Diagnostic, DiagnosticSink, Label, LabelStyle, Level, Severity, WarningPolicy,
};

fn span(offset: usize) -> Span {
    let position = Position {
        source_id: SourceId(1),
        revision: Revision(1),
        offset,
        line: 1,
        column: offset + 1,
    };
    Span {
        start: position,
        end: position,
    }
}

#[test]
fn registry_exposes_stable_codes_and_severities() {
    assert_eq!(DiagId::TYPE_MISMATCH.code(), "TYPE_MISMATCH");
    assert_eq!(DiagId::TYPE_MISMATCH.severity(), Severity::Error);
    assert_eq!(DiagId::UNUSED_BINDING.severity(), Severity::Warning);
    assert!(DiagId::UNUSED_BINDING.warnings_allowed());
    assert!(!DiagId::TYPE_MISMATCH.warnings_allowed());
}

#[test]
fn registry_classifies_current_runtime_and_bnc_codes() {
    for code in [
        "BNC",
        "BNC_ENGINE",
        "DOUBLE_RELEASE",
        "FUNCTION_NOT_FOUND",
        "USE_AFTER_RELEASE",
    ] {
        let id = DiagId::from_code(code)
            .unwrap_or_else(|| panic!("current producer code {code} must be registered"));
        assert_eq!(id.code(), code);
        assert_eq!(id.severity(), Severity::Error);
    }
}

#[test]
fn typed_diagnostic_values_render_deterministically() {
    let rendered = super::catalog::substitute(
        "signed={$signed}; unsigned={$unsigned}; enabled={$enabled}; name={$name}",
        &[
            ("signed".into(), (-7_i64).into()),
            ("unsigned".into(), 9_u64.into()),
            ("enabled".into(), true.into()),
            ("name".into(), "value".into()),
        ],
    )
    .expect("typed substitution");
    assert_eq!(rendered, "signed=-7; unsigned=9; enabled=true; name=value");
}

#[test]
fn catalog_rejects_arguments_outside_the_identity_schema() {
    let catalog = Catalog::embedded_en_us().expect("embedded catalog");
    let base = |args| super::DiagnosticSpec {
        id: DiagId::TYPE_MISMATCH,
        effective_severity: Severity::Error,
        args,
        labels: Vec::new(),
    };
    assert!(catalog.render(&base(Vec::new())).is_err());
    assert!(
        catalog
            .render(&base(vec![("unknown".into(), "value".into())]))
            .is_err()
    );
    assert!(
        catalog
            .render(&base(vec![("message".into(), 1_u64.into())]))
            .is_err()
    );
    assert!(
        catalog
            .render(&base(vec![
                ("message".into(), "first".into()),
                ("message".into(), "second".into()),
            ]))
            .is_err()
    );
}

#[test]
fn warning_policy_obeys_config_global_and_cli_precedence() {
    let mut policy = WarningPolicy::from_config(
        "[warnings]\ndefault = \"error\"\n[warnings.levels]\nUNUSED_BINDING = \"allow\"\n",
    )
    .expect("warning config");
    assert_eq!(policy.level(DiagId::UNUSED_BINDING), Level::Allow);
    assert_eq!(policy.level(DiagId::UNUSED_IMPORT), Level::Error);
    policy.set_warnings_as_errors(true);
    assert_eq!(policy.level(DiagId::UNUSED_BINDING), Level::Error);
    policy
        .set_cli(DiagId::UNUSED_BINDING, Level::Allow)
        .expect("CLI override");
    assert_eq!(policy.level(DiagId::UNUSED_BINDING), Level::Allow);
    assert_eq!(policy.level(DiagId::TYPE_MISMATCH), Level::Error);
}

#[test]
fn warning_policy_rejects_invalid_codes_levels_and_hard_allow() {
    assert!(WarningPolicy::from_config("[warnings.levels]\nUNKNOWN = \"warn\"\n").is_err());
    assert!(WarningPolicy::from_config("[warnings]\ndefault = \"allow\"\n").is_err());
    assert!(WarningPolicy::from_config("[warnings.levels]\nTYPE_MISMATCH = \"allow\"\n").is_err());
    assert!(WarningPolicy::from_config("[warnings]\ndefault = \"maybe\"\n").is_err());
    assert!(WarningPolicy::from_config("[warnings]\nunknown = \"warn\"\n").is_err());
    assert!(
        WarningPolicy::from_config("[warnings]\ndefault = \"warn\"\ndefault = \"error\"\n")
            .is_err()
    );
}

#[test]
fn warning_config_preserves_hash_inside_quoted_values() {
    let error = WarningPolicy::from_config("[warnings]\ndefault = \"warn#still-value\"\n")
        .expect_err("quoted hash belongs to the value");
    assert!(error.contains("warn#still-value"));
}

#[test]
fn sink_deduplicates_before_rendering_and_can_allow_warnings() {
    let primary = Label {
        span: span(3),
        style: LabelStyle::Primary,
        text: None,
    };
    let mut sink = DiagnosticSink::default();
    sink.emit(DiagId::TYPE_MISMATCH, Vec::new(), vec![primary.clone()]);
    sink.emit(DiagId::TYPE_MISMATCH, Vec::new(), vec![primary]);
    assert_eq!(sink.len(), 1);
    sink.set_level(DiagId::UNUSED_BINDING, Level::Allow)
        .expect("warnings may be allowed");
    sink.emit(
        DiagId::UNUSED_BINDING,
        vec![("name".into(), "temporary".into())],
        vec![Label {
            span: span(5),
            style: LabelStyle::Primary,
            text: None,
        }],
    );
    assert_eq!(sink.len(), 1);
}

#[test]
fn sink_does_not_merge_different_sources_or_revisions() {
    let mut sink = DiagnosticSink::default();
    for (source_id, revision) in [(1, 1), (2, 1), (1, 2)] {
        let position = Position {
            source_id: SourceId(source_id),
            revision: Revision(revision),
            offset: 3,
            line: 1,
            column: 4,
        };
        sink.emit(
            DiagId::TYPE_MISMATCH,
            Vec::new(),
            vec![Label {
                span: Span {
                    start: position,
                    end: position,
                },
                style: LabelStyle::Primary,
                text: None,
            }],
        );
    }
    assert_eq!(sink.len(), 3);
}

#[test]
fn sink_retains_effective_severity_as_structured_data() {
    let mut sink = DiagnosticSink::default();
    sink.set_level(DiagId::UNUSED_BINDING, Level::Error)
        .expect("warnings may be promoted");
    sink.emit(
        DiagId::UNUSED_BINDING,
        vec![("name".into(), "temporary".into())],
        vec![Label {
            span: span(1),
            style: LabelStyle::Primary,
            text: None,
        }],
    );
    let spec = &sink.specs()[0];
    assert_eq!(spec.id.severity(), Severity::Warning);
    assert_eq!(spec.effective_severity, Severity::Error);
    let rendered = Catalog::embedded_en_us()
        .expect("embedded catalog")
        .render(spec)
        .expect("rendered diagnostic");
    assert_eq!(rendered.severity, Severity::Error);
}

#[test]
fn hard_errors_cannot_be_suppressed() {
    let mut sink = DiagnosticSink::default();
    assert!(sink.set_level(DiagId::TYPE_MISMATCH, Level::Allow).is_err());
}

#[test]
fn embedded_catalog_covers_registry_and_renders_arguments_lazily() {
    let catalog = super::Catalog::embedded_en_us().expect("embedded catalog");
    assert_eq!(catalog.len(), DiagId::all().count());
    let span = span(7);
    let spec = super::DiagnosticSpec {
        id: DiagId::UNUSED_BINDING,
        effective_severity: Severity::Warning,
        args: vec![("name".into(), "temporary".into())],
        labels: vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    };
    let rendered = catalog.render(&spec).expect("render spec");
    assert_eq!(rendered.code, "UNUSED_BINDING");
    assert_eq!(rendered.severity, Severity::Warning);
    assert!(rendered.message.contains("temporary"));
    assert_eq!(rendered.labels.len(), 1);

    let division = super::DiagnosticSpec {
        id: DiagId::DIVISION_BY_ZERO,
        effective_severity: Severity::Error,
        args: vec![("operation".into(), "DIV".into())],
        labels: vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    };
    let rendered_division = catalog.render(&division).expect("render division error");
    assert_eq!(rendered_division.causes.len(), 1);
    assert!(rendered_division.help.is_some());

    let missing = super::DiagnosticSpec {
        id: DiagId::NAME_NOT_FOUND,
        effective_severity: Severity::Error,
        args: vec![
            ("name".into(), "missingField".into()),
            ("context".into(), "object member".into()),
        ],
        labels: vec![Label {
            span,
            style: LabelStyle::Primary,
            text: None,
        }],
    };
    let rendered_missing = catalog.render(&missing).expect("render missing name");
    assert!(rendered_missing.message.contains("missingField"));
    assert_eq!(rendered_missing.causes.len(), 1);
    assert!(rendered_missing.help.is_some());
}

#[test]
fn catalog_rejects_duplicate_ids_and_missing_required_attributes() {
    let duplicate = "type-mismatch = first\n    .title = Type mismatch\n    .code = TYPE_MISMATCH\ntype-mismatch = second\n";
    assert!(super::Catalog::from_ftl(duplicate).is_err());
    let missing_title = "type-mismatch = message\n    .code = TYPE_MISMATCH\n";
    assert!(super::Catalog::from_ftl(missing_title).is_err());
    assert!(
        super::catalog::parse_shard(
            "type-mismatch =   \n    .title = Title\n    .code = TYPE_MISMATCH\n"
        )
        .is_err()
    );
    assert!(
        super::catalog::parse_shard(
            "type-mismatch = message\n    .title =   \n    .code = TYPE_MISMATCH\n"
        )
        .is_err()
    );
}

#[test]
fn fluent_subset_rejects_duplicate_attributes_and_unknown_arguments() {
    let duplicate = "type-mismatch = {$message}\n    .title = First\n    .title = Second\n    .code = TYPE_MISMATCH\n";
    assert!(
        super::catalog::parse_shard(duplicate)
            .expect_err("duplicate title")
            .contains("duplicate Fluent attribute: title")
    );
    let unknown =
        "type-mismatch = {$unknown}\n    .title = Type mismatch\n    .code = TYPE_MISMATCH\n";
    assert!(super::catalog::parse_shard(unknown).is_ok());
    assert!(
        super::Catalog::from_ftl(unknown)
            .expect_err("unknown argument")
            .contains("unknown catalog argument")
    );
}

#[test]
fn fluent_subset_supports_multiline_values_and_catalog_label_defaults() {
    let entries = super::catalog::parse_shard(
            "type-mismatch = first {$expected}\n    second line\n    .title = Type mismatch\n    .code = TYPE_MISMATCH\n    .label = expected {$expected}\n      here\n    .label_secondary = declared here\n",
        )
        .expect("supported multiline Fluent subset");
    assert_eq!(entries[0].message, "first {$expected}\nsecond line");
    assert_eq!(
        entries[0].label.as_deref(),
        Some("expected {$expected}\nhere")
    );

    let catalog = Catalog::embedded_en_us().expect("embedded catalog");
    let diagnostic = super::DiagnosticSpec {
        id: DiagId::TYPE_MISMATCH,
        effective_severity: Severity::Error,
        args: vec![
            ("expected".into(), "INTEGER".into()),
            ("actual".into(), "STRING".into()),
            ("context".into(), "assignment".into()),
        ],
        labels: vec![
            Label {
                span: span(1),
                style: LabelStyle::Primary,
                text: None,
            },
            Label {
                span: span(2),
                style: LabelStyle::Secondary,
                text: Some("producer detail".into()),
            },
        ],
    };
    let rendered = catalog.render(&diagnostic).expect("render labels");
    assert_eq!(
        rendered.labels[0].text.as_deref(),
        Some("incompatible value")
    );
    assert_eq!(rendered.labels[1].text.as_deref(), Some("producer detail"));
}

#[test]
fn embedded_catalog_is_loaded_once_and_reused() {
    let first = super::Catalog::embedded_global();
    let second = super::Catalog::embedded_global();
    assert!(std::ptr::eq(first, second));
    assert_eq!(first.len(), DiagId::all().count());
}

#[test]
fn overlay_replaces_only_present_entries_and_keeps_embedded_fallback() {
    use std::fs;

    let directory = std::env::temp_dir().join(format!(
        "bn-diag-overlay-{}-{}",
        std::process::id(),
        // `tests::name`: ':' is not valid in a Windows file name.
        std::thread::current()
            .name()
            .unwrap_or("test")
            .replace(':', "_")
    ));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).expect("overlay directory");
    fs::write(
            directory.join("lex.ftl"),
            "lexical-error = Found {$found}, expected {$expected}.\n    .title = Erro lexical personalizado\n    .code = E0001\n    .label = token inválido\n",
        )
        .expect("overlay shard");

    let catalog = super::Catalog::embedded_en_us_with_overlay(&directory).expect("overlay catalog");
    let lexical = super::DiagnosticSpec {
        id: DiagId::LEXICAL,
        effective_severity: Severity::Error,
        args: vec![
            ("found".into(), "bad token".into()),
            ("expected".into(), "a valid Basic Next token".into()),
        ],
        labels: vec![Label {
            span: span(0),
            style: LabelStyle::Primary,
            text: None,
        }],
    };
    assert_eq!(
        catalog.render(&lexical).expect("lexical render").title,
        "Erro lexical personalizado"
    );
    let parse = super::DiagnosticSpec {
        id: DiagId::PARSE,
        effective_severity: Severity::Error,
        args: vec![
            ("expected".into(), "AS".into()),
            (
                "context".into(),
                "the current declaration or statement".into(),
            ),
        ],
        labels: Vec::new(),
    };
    assert_eq!(
        catalog.render(&parse).expect("embedded fallback").code,
        "E0100"
    );
    fs::remove_dir_all(directory).expect("remove overlay");
}

#[test]
fn explicitly_selected_missing_overlay_is_an_error() {
    let directory =
        std::env::temp_dir().join(format!("bn-missing-diag-overlay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let error = Catalog::embedded_en_us_with_overlay(&directory)
        .expect_err("explicitly selected missing overlay must fail");
    assert!(error.contains("not a readable directory"));
    assert!(error.contains(&directory.display().to_string()));
}

#[test]
fn diagnostics_directory_is_relative_to_selected_config() {
    let config = std::path::Path::new("/project/config/config.toml");
    assert_eq!(
        super::diagnostic_directory_from_config(
            "[diagnostics]\ndir = \"catalogs/en-US#local\" # comment\n",
            config,
        )
        .expect("diagnostics config"),
        Some(std::path::PathBuf::from(
            "/project/config/catalogs/en-US#local"
        ))
    );
    assert!(
        super::diagnostic_directory_from_config(
            "[diagnostics]\ndir = \"one\"\ndir = \"two\"\n",
            config,
        )
        .is_err()
    );
    assert!(
        super::diagnostic_directory_from_config("[diagnostics]\nunknown = \"value\"\n", config,)
            .is_err()
    );
}

#[test]
fn catalog_path_precedence_is_environment_config_install_embedded() {
    let root = std::env::temp_dir().join(format!("bn-diag-precedence-{}", std::process::id()));
    let environment = root.join("environment");
    let configured = root.join("configured");
    let installed = root.join("installed");
    for (directory, title) in [
        (&environment, "Environment"),
        (&configured, "Configured"),
        (&installed, "Installed"),
    ] {
        std::fs::create_dir_all(directory).expect("overlay directory");
        std::fs::write(
                directory.join("lex.ftl"),
                format!("lexical-error = Found {{$found}}, expected {{$expected}}.\n    .title = {title}\n    .code = E0001\n"),
            )
            .expect("overlay fixture");
    }
    let title = |catalog: Catalog| {
        catalog
            .render(&super::DiagnosticSpec {
                id: DiagId::LEXICAL,
                effective_severity: Severity::Error,
                args: vec![
                    ("found".into(), "bad token".into()),
                    ("expected".into(), "a valid Basic Next token".into()),
                ],
                labels: Vec::new(),
            })
            .expect("render")
            .title
    };
    let p1 = Catalog::selected_from_paths(Some(&environment), Some(&configured), Some(&installed));
    assert_eq!(title(p1.expect("environment")), "Environment");
    let p2 = Catalog::selected_from_paths(None, Some(&configured), Some(&installed));
    assert_eq!(title(p2.expect("configured")), "Configured");
    assert_eq!(
        title(Catalog::selected_from_paths(None, None, Some(&installed)).expect("installed")),
        "Installed"
    );
    assert_eq!(
        title(Catalog::selected_from_paths(None, None, None).expect("embedded")),
        "Lexical error"
    );
    std::fs::remove_dir_all(root).expect("remove precedence fixtures");
}

#[test]
fn legacy_lexical_diagnostic_bridges_to_catalog() {
    let source = SourceFile::new("main.bn", "@");
    let diagnostic = Diagnostic::lexical("invalid token", span(0));
    let spec = diagnostic.spec().expect("registered lexical code");
    assert_eq!(spec.id, DiagId::LEXICAL);
    assert_eq!(
        spec.args,
        vec![
            ("found".into(), "invalid token".into()),
            ("expected".into(), "a valid Basic Next token".into()),
        ]
    );
    let rendered = diagnostic.render_with_catalog(&source, super::Catalog::embedded_global());
    assert!(rendered.starts_with("error[E0001]: Lexical error: Found 'invalid token'"));
    assert!(rendered.contains("invalid token"));
}

#[test]
fn typed_lexical_and_parser_diagnostics_keep_compatibility_text() {
    let lexical =
        Diagnostic::lexical_facts("§", "a Basic Next token", span(0)).expect("lexical facts");
    assert!(lexical.message.contains("§"));
    assert!(lexical.message.contains("a Basic Next token"));

    let parse =
        Diagnostic::parse_facts("AS", "a binding declaration", span(0)).expect("parser facts");
    // The context is a fact for overlays; the message states only what
    // was expected.
    assert!(parse.message.contains("AS"));
}

#[test]
fn legacy_parse_diagnostic_bridges_to_catalog() {
    let source = SourceFile::new("main.bn", "LET");
    let diagnostic = Diagnostic {
        code: "E0100",
        message: "expected AS".into(),
        span: span(0),
        structured: None,
    };
    let spec = diagnostic.spec().expect("registered parse code");
    assert_eq!(spec.id, DiagId::PARSE);
    let rendered = diagnostic.render_with_catalog(&source, super::Catalog::embedded_global());
    assert!(rendered.starts_with("error[E0100]: Syntax error: Expected AS"));
}

#[test]
fn catalog_renderer_preserves_unicode_lines_and_crlf_coordinates() {
    let source = SourceFile::new("unicode.bn", "LET α AS STRING\r\nPRINT α\r\n");
    let position = Position {
        source_id: source.source_id,
        revision: source.revision,
        offset: 22,
        line: 2,
        column: 7,
    };
    let diagnostic = Diagnostic::structured(
        DiagId::TYPE_MISMATCH,
        vec![
            ("expected".into(), "INTEGER".into()),
            ("actual".into(), "STRING".into()),
            ("context".into(), "PRINT operand".into()),
        ],
        vec![Label {
            span: Span {
                start: position,
                end: position,
            },
            style: LabelStyle::Primary,
            text: None,
        }],
    )
    .expect("structured type mismatch");
    let rendered = diagnostic.render_with_catalog(&source, Catalog::embedded_global());
    assert!(rendered.contains("unicode.bn:2:7"));
    assert!(rendered.contains("PRINT α"));
    assert!(!rendered.contains("PRINT α\r"));
    assert!(rendered.contains("Expected INTEGER, but found STRING"));
    // The catalog's cause and help follow the excerpt, in that order.
    let tail: Vec<&str> = rendered.lines().rev().take(2).collect();
    assert_eq!(
        tail,
        [
            "  = help: convert the value or change the receiving declaration to the expected type",
            "  = cause: the value does not satisfy the operation's type contract",
        ]
    );
}

#[test]
fn legacy_runtime_diagnostic_bridges_to_catalog() {
    let diagnostic = Diagnostic {
        code: "INDEX_OUT_OF_BOUNDS",
        message: "index 4 is outside the vector".into(),
        span: span(2),
        structured: None,
    };
    let spec = diagnostic.spec().expect("runtime code is registered");
    assert_eq!(spec.id.code(), "INDEX_OUT_OF_BOUNDS");
    let rendered = Catalog::embedded_en_us()
        .expect("embedded catalog")
        .render(&spec)
        .expect("runtime catalog entry");
    assert_eq!(rendered.code, "INDEX_OUT_OF_BOUNDS");
    assert!(rendered.message.contains("index 4"));
}
