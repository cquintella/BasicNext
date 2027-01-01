// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Cell builders for the vector conformance matrix (`vector_matrix`). Every
//! cell is one BN program (or one `bnr` session input) with the exact output
//! the 0.7.md rules give, never one backend's output.

use super::matrix::Cell;

/// Declarations shared by cells whose element is a class or a subclass.
const CLASSES: &str = "CLASS Base\n    PUBLIC n AS INTEGER = 0\n    PUBLIC FUNCTION CONSTRUCTOR(k AS INTEGER)\n        SELF.n = k\n    END FUNCTION\nEND CLASS\n\nCLASS Derived EXTENDS Base\n    PUBLIC FUNCTION CONSTRUCTOR(k AS INTEGER)\n        SUPER(k)\n    END FUNCTION\nEND CLASS\n\n";

/// Declarations shared by cells whose element is a `STRUCT`.
const STRUCTS: &str = "STRUCT Point\n    x AS INTEGER = 0\n    y AS INTEGER = 0\nEND STRUCT\n\nSTRUCT Bag\n    items AS INTEGER[2] = [0, 0]\nEND STRUCT\n\n";

/// One element type of the matrix.
pub struct Element {
    pub name: &'static str,
    pub ty: &'static str,
    init: &'static str,
    other: &'static str,
    decls: &'static str,
    /// The `PRINT` expression of an element, or a readable field, and its
    /// expected text.
    expr: &'static str,
    expected: &'static str,
}

impl Element {
    fn spec(&self) -> Spec {
        Spec {
            ty: format!("{}[2]", self.ty),
            open_ty: format!("{}[]", self.ty),
            test_ty: format!("{}[2]", self.ty),
            init: self.init.to_owned(),
            other: self.other.to_owned(),
            len: 2,
            sum: 0,
            store_print: String::new(),
            zero_print: String::new(),
            row_store_print: String::new(),
            dim_prelude: String::new(),
        }
    }

    fn observe(&self, access: &str) -> (String, String) {
        (self.expr.replace("{}", access), self.expected.to_owned())
    }
}

pub const ELEMENTS: &[Element] = &[
    Element {
        name: "INTEGER",
        ty: "INTEGER",
        init: "[11, 22]",
        other: "[33, 44]",
        decls: "",
        expr: "{}",
        expected: "11",
    },
    Element {
        name: "INT16",
        ty: "INT16",
        init: "[11, 22]",
        other: "[33, 44]",
        decls: "",
        expr: "{}",
        expected: "11",
    },
    Element {
        name: "FLOAT",
        ty: "FLOAT",
        init: "[1.5, 2.5]",
        other: "[3.5, 4.5]",
        decls: "",
        expr: "{}",
        expected: "1.5",
    },
    Element {
        name: "BOOLEAN",
        ty: "BOOLEAN",
        init: "[TRUE, FALSE]",
        other: "[FALSE, FALSE]",
        decls: "",
        expr: "{}",
        expected: "TRUE",
    },
    Element {
        name: "STRING",
        ty: "STRING",
        init: "[\"a\", \"b\"]",
        other: "[\"c\", \"d\"]",
        decls: "",
        expr: "{}",
        expected: "a",
    },
    Element {
        name: "Base",
        ty: "Base",
        init: "[NEW Derived(1), NEW Derived(2)]",
        other: "[NEW Derived(3), NEW Derived(4)]",
        decls: CLASSES,
        expr: "{}.n",
        expected: "1",
    },
    Element {
        name: "Derived",
        ty: "Derived",
        init: "[NEW Derived(1), NEW Derived(2)]",
        other: "[NEW Derived(3), NEW Derived(4)]",
        decls: CLASSES,
        expr: "{}.n",
        expected: "1",
    },
    Element {
        name: "Point",
        ty: "Point",
        init: "[[1, 2], [3, 4]]",
        other: "[[5, 6], [7, 8]]",
        decls: STRUCTS,
        expr: "{}.x",
        expected: "1",
    },
    Element {
        name: "Bag",
        ty: "Bag",
        init: "[[[1, 2]], [[3, 4]]]",
        other: "[[[5, 6]], [[7, 8]]]",
        decls: STRUCTS,
        expr: "{}.items[1]",
        expected: "2",
    },
    Element {
        name: "DATE",
        ty: "DATE",
        init: "[Date.Parse(\"2026-12-28\"), Date.Parse(\"2000-01-05\")]",
        other: "[Date.Parse(\"2001-02-03\"), Date.Parse(\"2004-05-06\")]",
        decls: "",
        expr: "{}",
        expected: "2026-12-28",
    },
];

/// One vector type of a cell, with the literal texts around it.
#[derive(Clone)]
pub(super) struct Spec {
    /// The declaration spelling (`INTEGER[2]`, `INTEGER[n0][2]`).
    pub(super) ty: String,
    /// The open parameter spelling (`INTEGER[]`, `INTEGER[][2]`).
    pub(super) open_ty: String,
    /// The `IS` test spelling (`INTEGER[2]`, `INTEGER[][2]`).
    pub(super) test_ty: String,
    pub(super) init: String,
    pub(super) other: String,
    pub(super) len: usize,
    pub(super) sum: i64,
    pub(super) store_print: String,
    pub(super) zero_print: String,
    pub(super) row_store_print: String,
    /// Statements that bind computed dimensions before the declaration.
    pub(super) dim_prelude: String,
}

pub(super) struct PlaceCode {
    pub(super) decls: String,
    pub(super) prelude: String,
    pub(super) val: String,
    pub(super) target: Option<String>,
    pub(super) alternative: bool,
    pub(super) test_ty: String,
    pub(super) parameter_open: Option<String>,
    pub(super) runner_arg: String,
}

impl Spec {
    fn integer_2() -> Self {
        Self {
            ty: "INTEGER[2]".to_owned(),
            open_ty: "INTEGER[]".to_owned(),
            test_ty: "INTEGER[2]".to_owned(),
            init: "[11, 22]".to_owned(),
            other: "[33, 44]".to_owned(),
            len: 2,
            sum: 33,
            store_print: "[99, 22]".to_owned(),
            zero_print: "[0, 0]".to_owned(),
            row_store_print: String::new(),
            dim_prelude: String::new(),
        }
    }

    fn integer_2x2() -> Self {
        Self {
            ty: "INTEGER[2][2]".to_owned(),
            open_ty: "INTEGER[][2]".to_owned(),
            test_ty: "INTEGER[2][2]".to_owned(),
            init: "[[1, 2], [3, 4]]".to_owned(),
            other: "[[5, 6], [7, 8]]".to_owned(),
            len: 4,
            sum: 10,
            store_print: String::new(),
            zero_print: "[[0, 0], [0, 0]]".to_owned(),
            row_store_print: "[[9, 10], [3, 4]]".to_owned(),
            dim_prelude: String::new(),
        }
    }
}

/// The setup of a vector value in `place`, with or without its initializer.
#[expect(clippy::too_many_lines, reason = "one arm for each place")]
pub(super) fn place_code(spec: &Spec, place: &str, with_init: bool) -> Option<PlaceCode> {
    let (ty, init) = (&spec.ty, &spec.init);
    let code = |decls: String, prelude: String, val: &str, target: Option<&str>| PlaceCode {
        decls,
        prelude,
        val: val.to_owned(),
        target: target.map(str::to_owned),
        alternative: false,
        test_ty: spec.test_ty.clone(),
        parameter_open: None,
        runner_arg: String::new(),
    };
    match place {
        "local" => Some(code(
            String::new(),
            if with_init {
                format!("{}\nLET v AS {ty} = {init}", spec.dim_prelude)
            } else {
                format!("{}\nLET v AS {ty}", spec.dim_prelude)
            },
            "v",
            Some("v"),
        )),
        "parameter" => {
            if !with_init {
                return None;
            }
            let mut c = code(String::new(), String::new(), "p", None);
            c.parameter_open = Some(spec.open_ty.clone());
            c.test_ty.clone_from(&spec.open_ty);
            c.runner_arg.clone_from(init);
            Some(c)
        }
        "field class" => Some(code(
            format!(
                "CLASS Holder\n    PUBLIC v AS {ty}{}\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n",
                if with_init {
                    format!(" = {init}")
                } else {
                    String::new()
                }
            ),
            "LET h AS Holder = NEW Holder()".to_owned(),
            "h.v",
            Some("h.v"),
        )),
        "field struct" => Some(code(
            format!(
                "STRUCT Holder\n    v AS {ty}{}\nEND STRUCT\n",
                if with_init {
                    format!(" = {init}")
                } else {
                    String::new()
                }
            ),
            "LET h AS Holder".to_owned(),
            "h.v",
            Some("h.v"),
        )),
        "static" => Some(code(
            format!(
                "CLASS Keep\n    PUBLIC STATIC v AS {ty}{}\nEND CLASS\n",
                if with_init {
                    format!(" = {init}")
                } else {
                    String::new()
                }
            ),
            String::new(),
            "Keep.v",
            Some("Keep.v"),
        )),
        "element" => {
            let prelude = if with_init {
                format!(
                    "LET a0 AS {ty} = {init}\nLET a1 AS {ty} = {}\nLET outer AS {ty}[2] = [a0, a1]",
                    spec.other
                )
            } else {
                format!("LET outer AS {ty}[2]")
            };
            Some(code(String::new(), prelude, "outer[0]", Some("outer[0]")))
        }
        "alternative" => {
            let prelude = if with_init {
                format!("LET m AS {ty} OR NULL = {init}")
            } else {
                format!("LET m AS {ty} OR NULL")
            };
            let mut c = code(String::new(), prelude, "m", Some("m"));
            c.alternative = true;
            Some(c)
        }
        "result" => {
            let body = if with_init {
                format!("    LET r AS {ty} = {init}\n    RETURN r")
            } else {
                format!("    LET r AS {ty}\n    RETURN r")
            };
            Some(code(
                format!("FUNCTION Make() AS {ty}\n{body}\nEND FUNCTION\n"),
                String::new(),
                "Make()",
                None,
            ))
        }
        _ => None,
    }
}

pub(super) fn indent(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| format!("    {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn assemble(place: &PlaceCode, body: &str, wrap: bool) -> (String, String) {
    if let Some(open) = &place.parameter_open {
        let decls = format!(
            "{}\nFUNCTION Runner(p AS {open}) AS VOID\n{}\nEND FUNCTION\n",
            place.decls,
            indent(body)
        );
        let start = format!("Runner({})", place.runner_arg);
        return (decls, start);
    }
    let inner = if wrap && place.alternative {
        format!("IF m IS {} THEN\n{}\nEND IF", place.test_ty, indent(body))
    } else {
        body.to_owned()
    };
    let start = if place.prelude.is_empty() {
        inner
    } else {
        format!("{}\n{inner}", place.prelude)
    };
    (place.decls.clone(), start)
}

pub(super) fn cell(
    name: String,
    extra_decls: &str,
    decls: &str,
    start: &str,
    expected: &str,
) -> Cell {
    let expected = if expected.ends_with('\n') {
        expected.to_owned()
    } else {
        format!("{expected}\n")
    };
    Cell {
        name,
        source: format!(
            "{extra_decls}{decls}\nFUNCTION Start() AS VOID\n{}\nEND FUNCTION\n",
            indent(start)
        ),
        expected,
    }
}

pub const OPERATIONS: &[&str] = &[
    "declare",
    "default",
    "assign",
    "assign-self",
    "store-element",
    "store-row",
    "literal",
    "literal-rows",
    "pass",
    "return",
    "compare",
    "is",
    "for-each",
    "destructure",
    "len",
    "print",
    "release",
];

pub const PLACES: &[&str] = &[
    "local",
    "parameter",
    "field class",
    "field struct",
    "static",
    "element",
    "alternative",
    "result",
];

/// One operation in one place for the fixed `INTEGER[2]` (or `[2][2]` for a
/// row store) vector. `None` where the rules make the pair inapplicable.
#[expect(clippy::too_many_lines, reason = "one arm for each operation")]
fn operation_cell(op: &str, place: &str, one: &Spec, matrix: &Spec) -> Option<Cell> {
    let spec = match op {
        "store-row" | "literal-rows" => matrix,
        _ => one,
    };
    let name = format!("{op} / {place}");
    if op == "return" {
        return return_cell(&name, place, one);
    }
    if op == "release" && !matches!(place, "local" | "parameter") {
        return None;
    }
    match op {
        "declare" | "len" => {
            let p = place_code(spec, place, true)?;
            let body = format!("PRINT LEN({})", p.val);
            let (d, s) = assemble(&p, &body, true);
            Some(cell(name, "", &d, &s, &spec.len.to_string()))
        }
        "default" => {
            // A binding whose alternative has a vector member needs an
            // initializer; it has no default of its own.
            if place == "alternative" {
                return None;
            }
            let p = place_code(spec, place, false)?;
            let body = format!("PRINT {}", p.val);
            let (d, s) = assemble(&p, &body, false);
            Some(cell(name, "", &d, &s, &spec.zero_print))
        }
        "assign" => {
            let p = place_code(spec, place, true)?;
            if p.alternative {
                let body = format!(
                    "LET w AS {} = {}\nm = w\nIF m IS {} THEN\n    PRINT m\nEND IF",
                    spec.ty, spec.other, p.test_ty
                );
                let (d, s) = assemble(&p, &body, false);
                return Some(cell(name, "", &d, &s, &spec.other));
            }
            let target = p.target.as_ref()?;
            let body = format!(
                "LET w AS {} = {}\n{target} = w\nPRINT {}",
                spec.ty, spec.other, p.val
            );
            let (d, s) = assemble(&p, &body, false);
            Some(cell(name, "", &d, &s, &spec.other))
        }
        "assign-self" => {
            let p = place_code(spec, place, true)?;
            if p.alternative {
                let body = format!("m = m\nIF m IS {} THEN\n    PRINT m\nEND IF", p.test_ty);
                let (d, s) = assemble(&p, &body, false);
                return Some(cell(name, "", &d, &s, &spec.init));
            }
            let target = p.target.as_ref()?;
            let body = format!("{target} = {target}\nPRINT {}", p.val);
            let (d, s) = assemble(&p, &body, false);
            Some(cell(name, "", &d, &s, &spec.init))
        }
        "store-element" => {
            if spec.len != 2 {
                return None;
            }
            let p = place_code(spec, place, true)?;
            let target = p.target.as_ref()?;
            let body = format!("{target}[0] = 99\nPRINT {}", p.val);
            let (d, s) = assemble(&p, &body, true);
            Some(cell(name, "", &d, &s, &spec.store_print))
        }
        "store-row" => {
            let p = place_code(spec, place, true)?;
            let target = p.target.as_ref()?;
            let body = format!("{target}[0] = [9, 10]\nPRINT {}", p.val);
            let (d, s) = assemble(&p, &body, true);
            Some(cell(name, "", &d, &s, &spec.row_store_print))
        }
        "literal" | "literal-rows" | "print" => {
            let p = place_code(spec, place, true)?;
            let body = format!("PRINT {}", p.val);
            let (d, s) = assemble(&p, &body, true);
            Some(cell(name, "", &d, &s, &spec.init))
        }
        "pass" => {
            let p = place_code(spec, place, true)?;
            let decls = format!(
                "FUNCTION Take(v AS {}) AS INTEGER\n    LET total AS INTEGER = 0\n    FOR EACH x IN v\n        total = total + x\n    END FOR\n    RETURN total\nEND FUNCTION\n",
                spec.open_ty
            );
            let body = format!("PRINT Take({})", p.val);
            let (d, s) = assemble(&p, &body, true);
            let (d, s) = (format!("{decls}{d}"), s);
            Some(cell(name, "", &d, &s, &spec.sum.to_string()))
        }
        "compare" => {
            if place == "parameter" {
                let decls = format!(
                    "FUNCTION Same(p AS {}, w AS {}) AS VOID\n    PRINT p = p\n    PRINT p = w\nEND FUNCTION\n",
                    spec.open_ty, spec.open_ty
                );
                let start = format!("Same({}, {})", spec.init, spec.other);
                return Some(cell(name, "", &decls, &start, "TRUE\nFALSE"));
            }
            let p = place_code(spec, place, true)?;
            let body = format!(
                "PRINT {} = {}\nLET w AS {} = {}\nPRINT {} = w",
                p.val, p.val, spec.ty, spec.other, p.val
            );
            let (d, s) = assemble(&p, &body, true);
            Some(cell(name, "", &d, &s, "TRUE\nFALSE"))
        }
        "is" => {
            let p = place_code(spec, place, true)?;
            if p.alternative {
                let body = format!(
                    "PRINT m IS {}\nIF m IS {} THEN\n    PRINT LEN(m)\nEND IF",
                    p.test_ty, p.test_ty
                );
                let (d, s) = assemble(&p, &body, false);
                return Some(cell(name, "", &d, &s, "TRUE\n2"));
            }
            let body = format!("PRINT {} IS {}", p.val, p.test_ty);
            let (d, s) = assemble(&p, &body, false);
            Some(cell(name, "", &d, &s, "TRUE"))
        }
        "for-each" => {
            let p = place_code(spec, place, true)?;
            let body = format!(
                "LET total AS INTEGER = 0\nFOR EACH x IN {}\n    total = total + x\nEND FOR\nPRINT total",
                p.val
            );
            let (d, s) = assemble(&p, &body, true);
            Some(cell(name, "", &d, &s, &spec.sum.to_string()))
        }
        "destructure" => {
            if spec.len != 2 {
                return None;
            }
            let p = place_code(spec, place, true)?;
            let body = format!("LET [a, b] = {}\nPRINT a, b", p.val);
            let (d, s) = assemble(&p, &body, true);
            Some(cell(name, "", &d, &s, "11 22"))
        }
        "release" => {
            let p = place_code(spec, place, true)?;
            let body = format!("RELEASE {}\nPRINT \"ok\"", p.val);
            let (d, s) = assemble(&p, &body, false);
            Some(cell(name, "", &d, &s, "ok"))
        }
        _ => unreachable!("unknown operation {op}"),
    }
}

/// The `return` operation across places for the fixed `INTEGER[2]` vector.
fn return_cell(name: &str, place: &str, spec: &Spec) -> Option<Cell> {
    let ty = &spec.ty;
    let init = &spec.init;
    let (decls, start) = match place {
        "local" => (
            format!(
                "FUNCTION Make() AS {ty}\n    LET v AS {ty} = {init}\n    RETURN v\nEND FUNCTION\n"
            ),
            "PRINT Make()".to_owned(),
        ),
        "parameter" => (
            format!("FUNCTION Make(p AS {ty}) AS {ty}\n    RETURN p\nEND FUNCTION\n"),
            format!("PRINT Make({init})"),
        ),
        "field class" | "field struct" => {
            let p = place_code(spec, place, true)?;
            (
                format!(
                    "{}\nFUNCTION Make() AS {ty}\n    {}\n    RETURN {}\nEND FUNCTION\n",
                    p.decls, p.prelude, p.val
                ),
                "PRINT Make()".to_owned(),
            )
        }
        "static" => {
            let p = place_code(spec, place, true)?;
            (
                format!(
                    "{}\nFUNCTION Make() AS {ty}\n    RETURN {}\nEND FUNCTION\n",
                    p.decls, p.val
                ),
                "PRINT Make()".to_owned(),
            )
        }
        "element" => {
            let p = place_code(spec, place, true)?;
            (
                format!(
                    "FUNCTION Make() AS {ty}\n{}\n    RETURN {}\nEND FUNCTION\n",
                    indent(&p.prelude),
                    p.val
                ),
                "PRINT Make()".to_owned(),
            )
        }
        "alternative" => (
            format!(
                "FUNCTION Make() AS {ty}\n    LET m AS {ty} OR NULL = {init}\n    IF m IS {} THEN\n        RETURN m\n    END IF\n    RETURN {init}\nEND FUNCTION\n",
                spec.test_ty
            ),
            "PRINT Make()".to_owned(),
        ),
        "result" => (
            format!(
                "FUNCTION Inner() AS {ty}\n    LET v AS {ty} = {init}\n    RETURN v\nEND FUNCTION\n\nFUNCTION Make() AS {ty}\n    RETURN Inner()\nEND FUNCTION\n"
            ),
            "PRINT Make()".to_owned(),
        ),
        _ => return None,
    };
    Some(cell(name.to_owned(), "", &decls, &start, init))
}

/// Every operation crossed with every place where the rules apply.
pub fn operation_cells() -> Vec<Cell> {
    let one = Spec::integer_2();
    let matrix = Spec::integer_2x2();
    let mut cells = Vec::new();
    for op in OPERATIONS {
        for place in PLACES {
            if let Some(cell) = operation_cell(op, place, &one, &matrix) {
                cells.push(cell);
            }
        }
    }
    cells
}

/// Every element type crossed with every place: the vector is initialized
/// there, its length and its first element are read back.
pub fn element_cells() -> Vec<Cell> {
    let mut cells = Vec::new();
    for element in ELEMENTS {
        let spec = element.spec();
        for place in PLACES {
            let name = format!("element {} / {place}", element.name);
            let Some(p) = place_code(&spec, place, true) else {
                continue;
            };
            let (observe, value) = element.observe(&format!("{}[0]", p.val));
            let body = format!("PRINT LEN({})\nPRINT {observe}", p.val);
            let (d, s) = assemble(&p, &body, true);
            let expected = format!("2\n{value}");
            cells.push(cell(name, element.decls, &d, &s, &expected));
        }
    }
    cells
}

/// Every element type in a vector of computed length: alone and in an
/// alternative, whole values and elements are replaced, and the vector that
/// was copied keeps its own.
pub fn computed_cells() -> Vec<Cell> {
    let mut cells = Vec::new();
    for element in ELEMENTS {
        let Element {
            ty, init, other, ..
        } = element;
        let (first, value) = element.observe("first[0]");
        let (whole, _) = element.observe("v[0]");
        let body = format!(
            "LET n AS INTEGER = 2\nLET first AS {ty}[n] = {init}\nLET v AS {ty}[n] = {other}\nv = first\nPRINT LEN(v), {whole}\nv[0] = v[1]\nPRINT {first}"
        );
        let expected = format!("2 {value}\n{value}");
        let name = format!("computed {} / alone", element.name);
        cells.push(cell(name, element.decls, "", &body, &expected));
        let body = format!(
            "LET n AS INTEGER = 2\nLET first AS {ty}[n] = {init}\nLET given AS {ty}[n] = {other}\nLET v AS {ty}[n] OR NULL = given\nv = NULL\nv = first\nIF v IS {ty}[] THEN\n    PRINT LEN(v), {whole}\n    v[0] = v[1]\nEND IF\nPRINT {first}, v IS NULL"
        );
        let expected = format!("2 {value}\n{value} FALSE");
        let name = format!("computed {} / alternative", element.name);
        cells.push(cell(name, element.decls, "", &body, &expected));
    }
    cells
}
