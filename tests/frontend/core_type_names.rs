// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `Error` and `Task` are types of the language, visible in every module, so a
//! program declares no type with their names (0.7.md, "Scopes and bindings").

use bn_frontend::lexer::lex;
use bn_frontend::parser::parse;
use bn_frontend::semantic::analyze;
use bn_source::SourceFile;

fn check(declaration: &str) -> Result<(), bn_frontend::diagnostic::Diagnostic> {
    let text = format!("{declaration}\n\nFUNCTION Start() AS VOID\nEND FUNCTION\n");
    let source = SourceFile::new("core-type-names.bn", &text);
    let program = parse(&lex(&source)?)?;
    analyze(&program).map(|_| ())
}

fn declarations(name: &str) -> [String; 3] {
    [
        format!("CLASS {name}\n    PUBLIC n AS INTEGER = 1\nEND CLASS"),
        format!("STRUCT {name}\n    n AS INTEGER\nEND STRUCT"),
        format!("INTERFACE {name}\n    FUNCTION F() AS INTEGER\nEND INTERFACE"),
    ]
}

#[test]
fn a_type_cannot_have_the_name_of_a_core_type() {
    for name in ["Error", "Task"] {
        for declaration in declarations(name) {
            for declaration in [format!("EXPORT {declaration}"), declaration] {
                let refused = check(&declaration).expect_err(&declaration);
                assert_eq!(refused.code, "DUPLICATE_NAME", "{declaration}");
                assert!(refused.message.contains(name), "{refused:?}");
            }
        }
    }
}

#[test]
fn a_type_may_have_the_name_of_a_library_class() {
    for name in ["Queue", "Mutex", "Errors", "task"] {
        for declaration in declarations(name) {
            if let Err(refused) = check(&declaration) {
                panic!("{declaration}: {refused:?}");
            }
        }
    }
}
