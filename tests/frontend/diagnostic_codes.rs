// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Exact diagnostic tests for OO, semantic, and module codes: each test runs
//! the smallest `.bn` program that triggers its code and asserts the machine
//! code, primary span (`line:column`), and catalog key (`DiagId::fluent_id`).

pub mod semantic {
    use std::collections::BTreeMap;
    use std::fmt::Write;
    use std::path::{Path, PathBuf};

    use bn_diag::{Catalog, DiagId, Diagnostic};
    use bn_frontend::frontend_session::FrontendSession;
    use bn_frontend::lexer::lex;
    use bn_frontend::module_graph::load_with_overlays;
    use bn_frontend::parser::parse;
    use bn_frontend::semantic::analyze;
    use bn_source::SourceFile;

    fn analyze_err(name: &str, source: &str) -> Diagnostic {
        let file = SourceFile::new(name, source);
        let tokens = lex(&file).expect("lex source");
        let program = parse(&tokens).expect("parse source");
        analyze(&program).expect_err("expected semantic diagnostic")
    }

    fn assert_diagnostic(
        diagnostic: &Diagnostic,
        expected: DiagId,
        expected_start: (usize, usize),
        expected_catalog_key: &str,
    ) {
        assert_eq!(diagnostic.code, expected.code(), "diagnostic code");
        assert_eq!(
            (diagnostic.span.start().line, diagnostic.span.start().column),
            expected_start,
            "primary span line:column for {}",
            expected.code()
        );
        let spec = diagnostic
            .structured
            .as_ref()
            .expect("structured diagnostic payload");
        assert_eq!(spec.id, expected, "structured DiagId");
        assert_eq!(
            spec.id.fluent_id(),
            expected_catalog_key,
            "catalog key for {}",
            expected.code()
        );
        let rendered = Catalog::selected(None)
            .expect("load default catalog")
            .render(spec)
            .expect("catalog renders diagnostic spec");
        assert_eq!(rendered.code, expected.code(), "catalog-rendered code");
    }

    #[test]
    fn inheritance_cycle() {
        let source = "\
CLASS A EXTENDS B
END CLASS
CLASS B EXTENDS A
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
";
        let diagnostic = analyze_err("inheritance_cycle.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::INHERITANCE_CYCLE,
            (1, 1),
            "INHERITANCE_CYCLE",
        );
    }

    #[test]
    fn invalid_override() {
        let source = "\
CLASS Base
    PUBLIC FUNCTION Value() AS INTEGER
        RETURN 1
    END FUNCTION
END CLASS
CLASS Derived EXTENDS Base
    PUBLIC OVERRIDE FUNCTION Value() AS STRING
        RETURN \"two\"
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
";
        let diagnostic = analyze_err("invalid_override.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::INVALID_OVERRIDE,
            (7, 5),
            "INVALID_OVERRIDE",
        );
    }

    #[test]
    fn invalid_super() {
        let bare = "\
FUNCTION Start() AS VOID
    LET x AS INTEGER = SUPER
END FUNCTION
";
        let file = SourceFile::new("invalid_super_bare.bn", bare);
        let tokens = lex(&file).expect("lex source");
        let bare_diag = parse(&tokens).expect_err("bare SUPER rejected at parse");
        assert_diagnostic(&bare_diag, DiagId::INVALID_SUPER, (2, 24), "INVALID_SUPER");

        let source = "\
FUNCTION Start() AS VOID
    SUPER()
END FUNCTION
";
        let diagnostic = analyze_err("invalid_super.bn", source);
        assert_diagnostic(&diagnostic, DiagId::INVALID_SUPER, (2, 5), "INVALID_SUPER");
    }

    #[test]
    fn invalid_destructor() {
        let source = "\
CLASS Box
    PUBLIC FUNCTION DESTRUCTOR(x AS INTEGER)
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
";
        let diagnostic = analyze_err("invalid_destructor.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::INVALID_DESTRUCTOR,
            (2, 5),
            "INVALID_DESTRUCTOR",
        );
    }

    #[test]
    fn duplicate_interface() {
        let source = "\
INTERFACE I
    FUNCTION Run() AS VOID
END INTERFACE
CLASS C IMPLEMENTS I, I
    PUBLIC FUNCTION Run() AS VOID
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
";
        let diagnostic = analyze_err("duplicate_interface.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::DUPLICATE_INTERFACE,
            (4, 1),
            "DUPLICATE_INTERFACE",
        );
    }

    #[test]
    fn missing_return() {
        let source = "\
FUNCTION Value() AS INTEGER
    LET x AS INTEGER = 1
END FUNCTION
FUNCTION Start() AS VOID
END FUNCTION
";
        let diagnostic = analyze_err("missing_return.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::MISSING_RETURN,
            (1, 21),
            "MISSING_RETURN",
        );
    }

    #[test]
    fn type_name_as_value() {
        let source = "\
FUNCTION Start() AS VOID
    LET x AS INTEGER = INTEGER
END FUNCTION
";
        let diagnostic = analyze_err("type_name_as_value.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::TYPE_NAME_AS_VALUE,
            (2, 24),
            "TYPE_NAME_AS_VALUE",
        );
    }

    #[test]
    fn unresolved_type() {
        let source = "\
FUNCTION Work() AS VOID
END FUNCTION
FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC(Work)
    IF t IS Task THEN
        PRINT t.Wait(100).Missing
    END IF
END FUNCTION
";
        let diagnostic = analyze_err("unresolved_type.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::UNRESOLVED_TYPE,
            (6, 15),
            "UNRESOLVED_TYPE",
        );
    }

    #[test]
    fn module_limit() {
        let root = PathBuf::from("/virtual-module-limit");
        let max_modules = bn_limits::source::MAX_MODULES;

        let build_overlays = |imported_count: usize| -> (PathBuf, BTreeMap<PathBuf, String>) {
            let mut overlays = BTreeMap::new();
            let mut main_source = String::new();
            for index in 0..imported_count {
                let module_name = format!("Mod{index}");
                writeln!(main_source, "IMPORT {module_name} AS M{index}").expect("write to String");
                overlays.insert(
                    root.join(format!("{module_name}.bn")),
                    "EXPORT FUNCTION Ping() AS VOID\nEND FUNCTION\n".to_owned(),
                );
            }
            main_source.push_str("FUNCTION Start() AS VOID\nEND FUNCTION\n");
            let entry = root.join("main.bn");
            overlays.insert(entry.clone(), main_source);
            (entry, overlays)
        };

        let mut session = FrontendSession::default();
        let (at_limit_entry, at_limit_overlays) = build_overlays(max_modules - 1);
        let loaded = load_with_overlays(&at_limit_entry, &mut session, &at_limit_overlays)
            .expect("graph at MAX_MODULES succeeds");
        assert_eq!(loaded.modules.len(), max_modules);

        let mut session_over = FrontendSession::default();
        let (over_limit_entry, over_limit_overlays) = build_overlays(max_modules);
        let error = load_with_overlays(
            Path::new(&over_limit_entry),
            &mut session_over,
            &over_limit_overlays,
        )
        .expect_err("graph past MAX_MODULES must fail with MODULE_LIMIT");
        assert_diagnostic(
            &error.diagnostic,
            DiagId::MODULE_LIMIT,
            (max_modules, 1),
            "MODULE_LIMIT",
        );
    }

    #[test]
    fn module_not_resolved() {
        let source = "\
IMPORT MissingMod AS M
FUNCTION Start() AS VOID
END FUNCTION
";
        let diagnostic = analyze_err("module_not_resolved.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::MODULE_NOT_RESOLVED,
            (1, 1),
            "MODULE_NOT_RESOLVED",
        );
    }

    #[test]
    fn async_return_type() {
        let source = "\
FUNCTION Work() AS INT64
    RETURN 1
END FUNCTION
FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC(Work)
END FUNCTION
";
        let diagnostic = analyze_err("async_return_type.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::ASYNC_RETURN_TYPE,
            (5, 36),
            "ASYNC_RETURN_TYPE",
        );
    }

    #[test]
    fn async_target() {
        let source = "\
FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC(1)
END FUNCTION
";
        let file = SourceFile::new("async_target.bn", source);
        let tokens = lex(&file).expect("lex source");
        let diagnostic = parse(&tokens).expect_err("expected ASYNC_TARGET");
        assert_diagnostic(&diagnostic, DiagId::ASYNC_TARGET, (2, 36), "ASYNC_TARGET");
    }

    #[test]
    fn await_result_type() {
        let source = "\
FUNCTION Work() AS INTEGER OR Error
    RETURN 1
END FUNCTION
FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC(Work)
    IF t IS Task THEN
        LET x AS INTEGER = AWAIT(t, 5)
    END IF
END FUNCTION
";
        let diagnostic = analyze_err("await_result_type.bn", source);
        assert_diagnostic(&diagnostic, DiagId::TYPE_MISMATCH, (7, 28), "type-mismatch");
    }

    /// Checks that `line`, with `t` a task of an `INTEGER`, is refused.
    fn refuses_untyped_await(line: &str, column: usize) {
        let source = format!(
            "\
FUNCTION Work() AS INTEGER OR Error
    RETURN 1
END FUNCTION
FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC(Work)
    IF t IS Task THEN
        {line}
    END IF
END FUNCTION
"
        );
        let diagnostic = analyze_err("await_without_type.bn", &source);
        assert_diagnostic(
            &diagnostic,
            DiagId::TYPE_MISMATCH,
            (7, column),
            "type-mismatch",
        );
    }

    #[test]
    fn await_without_a_type() {
        refuses_untyped_await("PRINT AWAIT(t, 5)", 15);
        refuses_untyped_await("PRINT 1, t.Wait(5)", 18);
        refuses_untyped_await("EPRINT AWAIT(t, 5)", 16);
        refuses_untyped_await("PRINT TYPEOF(AWAIT(t, 5))", 22);
        refuses_untyped_await("PRINT AWAIT(t, 5) AS INT64", 15);
    }

    #[test]
    fn await_timeout() {
        let source = "\
FUNCTION Work() AS VOID
END FUNCTION
FUNCTION Start() AS VOID
    LET t AS Task OR Error = ASYNC(Work)
    IF t IS Task THEN
        t.Wait(0)
    END IF
END FUNCTION
";
        let diagnostic = analyze_err("await_timeout.bn", source);
        assert_diagnostic(&diagnostic, DiagId::AWAIT_TIMEOUT, (6, 16), "AWAIT_TIMEOUT");
    }

    #[test]
    fn invalid_host_args_use() {
        let source = "\
FUNCTION Start() AS VOID
    LET x AS STRING = HOST.Args
END FUNCTION
";
        let diagnostic = analyze_err("invalid_host_args_use.bn", source);
        assert_diagnostic(
            &diagnostic,
            DiagId::INVALID_HOST_ARGS_USE,
            (2, 23),
            "INVALID_HOST_ARGS_USE",
        );
    }
}

/// Codes the lexer and the statement checks emit: same assertions as
/// `semantic` (code, `line:column`, catalog key), kept apart so each module
/// counts its own tests.
pub mod input_and_lexical {
    use bn_diag::{Catalog, DiagId, Diagnostic};
    use bn_frontend::lexer::lex;
    use bn_frontend::parser::parse;
    use bn_frontend::semantic::analyze;
    use bn_source::SourceFile;

    fn assert_diagnostic(
        diagnostic: &Diagnostic,
        expected: DiagId,
        expected_start: (usize, usize),
        expected_catalog_key: &str,
    ) {
        assert_eq!(diagnostic.code, expected.code(), "diagnostic code");
        assert_eq!(
            (diagnostic.span.start().line, diagnostic.span.start().column),
            expected_start,
            "primary span line:column for {}",
            expected.code()
        );
        let spec = diagnostic
            .structured
            .as_ref()
            .expect("structured diagnostic payload");
        assert_eq!(spec.id, expected, "structured DiagId");
        assert_eq!(spec.id.fluent_id(), expected_catalog_key, "catalog key");
        let rendered = Catalog::selected(None)
            .expect("load default catalog")
            .render(spec)
            .expect("catalog renders diagnostic spec");
        assert_eq!(rendered.code, expected.code(), "catalog-rendered code");
    }

    #[test]
    fn lexical() {
        let file = SourceFile::new(
            "lexical.bn",
            "FUNCTION Start() AS VOID\n    PRINT \"abc\nEND FUNCTION\n",
        );
        let diagnostic = lex(&file).expect_err("an unterminated string is a lexical error");
        // The lexer builds the unstructured form (`Diagnostic::lexical`); the
        // registry still owns the machine code and the catalog key.
        assert_eq!(diagnostic.code, DiagId::LEXICAL.code(), "diagnostic code");
        assert_eq!(diagnostic.code, "E0001");
        assert_eq!(DiagId::LEXICAL.fluent_id(), "lexical-error", "catalog key");
        assert_eq!(
            (diagnostic.span.start().line, diagnostic.span.start().column),
            (2, 11),
            "primary span line:column"
        );
        assert_eq!(
            &*diagnostic.message,
            "string literals cannot contain a line break"
        );
    }

    #[test]
    fn input_prompt_type() {
        let file = SourceFile::new(
            "input_prompt_type.bn",
            "FUNCTION Start() AS VOID\n    LET x AS INTEGER = 0\n    INPUT 5, x\nEND FUNCTION\n",
        );
        let tokens = lex(&file).expect("lex source");
        let program = parse(&tokens).expect("parse source");
        let diagnostic = analyze(&program).expect_err("a non-STRING prompt is rejected");
        assert_diagnostic(
            &diagnostic,
            DiagId::INPUT_PROMPT_TYPE,
            (3, 11),
            "INPUT_PROMPT_TYPE",
        );
    }
}
