// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! An open parameter takes a vector with its element type and no other
//! (0.7.md, "Vectors", open parameter): the function reads the elements in
//! place, so an `INTEGER` vector passed as `FLOAT[]` would be read wrong.

use bn_frontend::lexer::lex;
use bn_frontend::parser::parse;
use bn_frontend::semantic::analyze;
use bn_source::SourceFile;

const DECLARATIONS: &str = r"
CLASS Meter
    PUBLIC last AS FLOAT = 0.0
    PUBLIC FUNCTION CONSTRUCTOR(v AS FLOAT[])
        SELF.last = v[0]
    END FUNCTION
    PUBLIC FUNCTION Read(v AS FLOAT[]) AS FLOAT
        RETURN v[0]
    END FUNCTION
END CLASS

CLASS Child EXTENDS Meter
    PUBLIC FUNCTION CONSTRUCTOR(v AS INTEGER[2])
        SUPER(PARENT_ARGUMENT)
    END FUNCTION
END CLASS

FUNCTION First(v AS FLOAT[]) AS FLOAT
    RETURN v[0]
END FUNCTION

FUNCTION Row(v AS FLOAT[][2]) AS FLOAT
    RETURN v[0][1]
END FUNCTION

FUNCTION Apply(f AS FUNCTION(FLOAT[]) AS FLOAT, v AS FLOAT[]) AS FLOAT
    RETURN f(v)
END FUNCTION
";

fn code(parent_argument: &str, body: &str) -> Result<(), &'static str> {
    let declarations = DECLARATIONS.replace("PARENT_ARGUMENT", parent_argument);
    let text = format!("{declarations}\nFUNCTION Start() AS VOID\n{body}\nEND FUNCTION\n");
    let source = SourceFile::new("open-parameter.bn", &text);
    let tokens = lex(&source).map_err(|diagnostic| diagnostic.code)?;
    let program = parse(&tokens).map_err(|diagnostic| diagnostic.code)?;
    analyze(&program)
        .map(|_| ())
        .map_err(|diagnostic| diagnostic.code)
}

const FLOATS: &str = "[1.5, 2.5]";
const VECTOR: &str = "LET a AS INTEGER[2] = [1, 2]\n";
const NARROW: &str = "LET a AS FLOAT32[2] = [1.5, 2.5]\n";
const REGION: &str = "LET a AS POINTER TO INT64[] = NEW INT64[2]\n";
const MATRIX: &str = "LET a AS INTEGER[2][2] = [[1, 2], [3, 4]]\n";
const METER: &str = "LET f AS FLOAT[2] = [1.5, 2.5]\nLET m AS Meter = NEW Meter(f)\n";

#[test]
fn a_vector_of_another_element_type_is_refused_wherever_it_is_passed() {
    for body in [
        format!("{VECTOR}PRINT First(a)"),
        format!("{NARROW}PRINT First(a)"),
        format!("{REGION}PRINT First(a)"),
        format!("{MATRIX}PRINT Row(a)"),
        format!("{VECTOR}LET m AS Meter = NEW Meter(a)\nPRINT m.last"),
        format!("{VECTOR}{METER}PRINT m.Read(a)"),
        format!("{VECTOR}PRINT Apply(First, a)"),
        format!("{VECTOR}LET g AS FUNCTION(FLOAT[]) AS FLOAT = First\nPRINT g(a)"),
    ] {
        let refused = code(FLOATS, &body).expect_err(&body);
        assert!(
            matches!(refused, "TYPE_MISMATCH" | "INVALID_CONSTRUCTOR"),
            "{body}: {refused}"
        );
    }
    assert_eq!(code("v", "PRINT 1"), Err("TYPE_MISMATCH"), "SUPER(v)");
}

#[test]
fn a_vector_of_the_element_type_is_accepted_in_every_form() {
    for body in [
        "LET a AS FLOAT[2] = [1.5, 2.5]\nPRINT First(a), Apply(First, a)".to_owned(),
        "LET a AS POINTER TO FLOAT[] = NEW FLOAT[2]\nPRINT First(a)".to_owned(),
        "LET a AS FLOAT[2][2] = [[1.5, 2.5], [3.5, 4.5]]\nPRINT Row(a)".to_owned(),
        "PRINT First([1.5, 2.5])".to_owned(),
        format!("{METER}PRINT m.Read(f), m.last"),
    ] {
        assert_eq!(code(FLOATS, &body), Ok(()), "{body}");
    }
}
