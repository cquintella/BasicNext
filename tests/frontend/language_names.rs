// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! No declaration of a program takes a word of the language: a reserved word,
//! or a function or type that the language declares itself (0.7.md, "Scopes
//! and bindings"; the lists are in `keywords.md`).

use bn_frontend::lexer::lex;
use bn_frontend::parser::parse;
use bn_frontend::semantic::analyze;
use bn_frontend::token::{language_names, reserved_words, special_float_literals};
use bn_source::SourceFile;

/// Each place where a program declares a name, with `NAME` in place of it.
const DECLARATIONS: [(&str, &str); 19] = [
    ("import", "IMPORT HOST.Console AS NAME\n"),
    ("module constant", "CONST NAME = 1\n"),
    ("typed module constant", "CONST NAME AS INTEGER = 1\n"),
    ("function", "FUNCTION NAME() AS VOID\nEND FUNCTION\n"),
    ("class", "CLASS NAME\n    PUBLIC x AS INTEGER\nEND CLASS\n"),
    ("struct", "STRUCT NAME\n    x AS INTEGER\nEND STRUCT\n"),
    (
        "interface",
        "INTERFACE NAME\n    FUNCTION Run() AS VOID\nEND INTERFACE\n",
    ),
    (
        "class field",
        "CLASS C\n    PUBLIC NAME AS INTEGER\nEND CLASS\n",
    ),
    (
        "static field",
        "CLASS C\n    PUBLIC STATIC NAME AS INTEGER = 1\nEND CLASS\n",
    ),
    (
        "struct field",
        "STRUCT S\n    NAME AS INTEGER\nEND STRUCT\n",
    ),
    (
        "method",
        "CLASS C\n    PUBLIC FUNCTION NAME() AS VOID\n    END FUNCTION\nEND CLASS\n",
    ),
    (
        "interface method",
        "INTERFACE I\n    FUNCTION NAME() AS VOID\nEND INTERFACE\n",
    ),
    (
        "parameter",
        "FUNCTION F(a AS INTEGER, NAME AS INTEGER) AS VOID\nEND FUNCTION\n",
    ),
    (
        "local",
        "FUNCTION F() AS VOID\n    LET NAME AS INTEGER = 1\nEND FUNCTION\n",
    ),
    (
        "second local",
        "FUNCTION F() AS VOID\n    LET a, NAME AS INTEGER = 1, 2\nEND FUNCTION\n",
    ),
    (
        "local constant",
        "FUNCTION F() AS VOID\n    CONST NAME = 1\nEND FUNCTION\n",
    ),
    (
        "FOR",
        "FUNCTION F() AS VOID\n    FOR NAME AS INTEGER = 0 TO 1\n    END FOR\nEND FUNCTION\n",
    ),
    (
        "FOR EACH",
        "FUNCTION F() AS VOID\n    FOR EACH NAME IN \"ab\"\n    END FOR\nEND FUNCTION\n",
    ),
    (
        "tested name",
        "FUNCTION F(v AS INTEGER OR NULL) AS VOID\n    IF v IS INTEGER AS NAME THEN\n    END IF\nEND FUNCTION\n",
    ),
];

fn first_code(source: &str) -> Option<String> {
    let source = SourceFile::new("language-names.bn", source);
    lex(&source)
        .and_then(|tokens| parse(&tokens))
        .err()
        .map(|refused| refused.code.to_string())
}

/// Whether `word` in this place is read as the start of another construct, so
/// the line is a syntax error (`PUBLIC PRIVATE AS INTEGER`). `AS` stands where a
/// name is missing.
fn starts_another_construct(place: &str, word: &str) -> bool {
    const MODIFIERS: [&str; 5] = ["FUNCTION", "PRIVATE", "PROTECTED", "PUBLIC", "STATIC"];
    const STATEMENTS: [&str; 7] = ["CONST", "END", "FOR", "IF", "LET", "REPEAT", "WHILE"];
    word == "AS"
        || match place {
            "class field" | "static field" => MODIFIERS.contains(&word),
            "struct field" => {
                MODIFIERS[1..].contains(&word) || STATEMENTS.contains(&word) || word == "SELF"
            }
            // `IS INTEGER AS STRING` reads the word as a type.
            "tested name" => true,
            "method" | "interface method" => matches!(word, "CONSTRUCTOR" | "DESTRUCTOR"),
            "FOR" => word == "EACH",
            _ => false,
        }
}

#[test]
fn no_declaration_takes_a_name_of_the_language() {
    let mut wrong = Vec::new();
    for (place, source) in DECLARATIONS {
        let mut expect = |name: &str, accepted: &[Option<&str>]| {
            let code = first_code(&source.replace("NAME", name));
            if !accepted.contains(&code.as_deref()) {
                wrong.push(format!("{place} {name}: {code:?}"));
            }
        };
        for word in reserved_words().iter().chain(special_float_literals()) {
            let refused: &[_] = if starts_another_construct(place, word) {
                &[Some("E0100"), Some("E0101")]
            } else {
                &[Some("DUPLICATE_NAME")]
            };
            expect(word, refused);
            expect(&word.to_lowercase(), &[Some("DUPLICATE_NAME")]);
        }
        for name in language_names() {
            expect(name, &[Some("DUPLICATE_NAME")]);
        }
        expect("Print", &[None]);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn other_names_stay_free() {
    for name in ["Queue", "Mutex", "Errors", "task", "String", "Len", "New"] {
        for declaration in [
            format!("CLASS {name}\n    PUBLIC n AS INTEGER = 1\nEND CLASS"),
            format!("STRUCT {name}\n    n AS INTEGER\nEND STRUCT"),
            format!("INTERFACE {name}\n    FUNCTION F() AS INTEGER\nEND INTERFACE"),
        ] {
            let text = format!("{declaration}\n\nFUNCTION Start() AS VOID\nEND FUNCTION\n");
            let source = SourceFile::new("free-names.bn", &text);
            let program = lex(&source).and_then(|tokens| parse(&tokens));
            if let Err(refused) = program.and_then(|program| analyze(&program).map(|_| ())) {
                panic!("{declaration}: {refused:?}");
            }
        }
    }
}
