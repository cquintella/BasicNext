// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Cell builders for the vector conformance matrix (`vector_matrix`). Every
//! cell is one BN program (or one `bnr` session input) with the exact output
//! the 0.7.md rules give, never one backend's output.

use std::collections::BTreeSet;
use std::fmt::Write as _;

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
    /// A bracket literal of this element is refused in an alternative
    /// destination; the cell initializes from a variable instead.
    literal_in_alt: bool,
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
            literal_in_alt: self.literal_in_alt,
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
        literal_in_alt: true,
    },
    Element {
        name: "INT16",
        ty: "INT16",
        init: "[11, 22]",
        other: "[33, 44]",
        decls: "",
        expr: "{}",
        expected: "11",
        literal_in_alt: true,
    },
    Element {
        name: "FLOAT",
        ty: "FLOAT",
        init: "[1.5, 2.5]",
        other: "[3.5, 4.5]",
        decls: "",
        expr: "{}",
        expected: "1.5",
        literal_in_alt: true,
    },
    Element {
        name: "BOOLEAN",
        ty: "BOOLEAN",
        init: "[TRUE, FALSE]",
        other: "[FALSE, FALSE]",
        decls: "",
        expr: "{}",
        expected: "TRUE",
        literal_in_alt: true,
    },
    Element {
        name: "STRING",
        ty: "STRING",
        init: "[\"a\", \"b\"]",
        other: "[\"c\", \"d\"]",
        decls: "",
        expr: "{}",
        expected: "a",
        literal_in_alt: true,
    },
    Element {
        name: "Base",
        ty: "Base",
        init: "[NEW Derived(1), NEW Derived(2)]",
        other: "[NEW Derived(3), NEW Derived(4)]",
        decls: CLASSES,
        expr: "{}.n",
        expected: "1",
        literal_in_alt: true,
    },
    Element {
        name: "Derived",
        ty: "Derived",
        init: "[NEW Derived(1), NEW Derived(2)]",
        other: "[NEW Derived(3), NEW Derived(4)]",
        decls: CLASSES,
        expr: "{}.n",
        expected: "1",
        literal_in_alt: true,
    },
    Element {
        name: "Point",
        ty: "Point",
        init: "[[1, 2], [3, 4]]",
        other: "[[5, 6], [7, 8]]",
        decls: STRUCTS,
        expr: "{}.x",
        expected: "1",
        literal_in_alt: true,
    },
    Element {
        name: "Bag",
        ty: "Bag",
        init: "[[[1, 2]], [[3, 4]]]",
        other: "[[[5, 6]], [[7, 8]]]",
        decls: STRUCTS,
        expr: "{}.items[1]",
        expected: "2",
        literal_in_alt: false,
    },
    Element {
        name: "DATE",
        ty: "DATE",
        init: "[Date.Parse(\"2026-12-28\"), Date.Parse(\"2000-01-05\")]",
        other: "[Date.Parse(\"2001-02-03\"), Date.Parse(\"2004-05-06\")]",
        decls: "",
        expr: "{}",
        expected: "2026-12-28",
        literal_in_alt: true,
    },
];

/// One vector type of a cell, with the literal texts around it.
#[derive(Clone)]
struct Spec {
    /// The declaration spelling (`INTEGER[2]`, `INTEGER[n0][2]`).
    ty: String,
    /// The open parameter spelling (`INTEGER[]`, `INTEGER[][2]`).
    open_ty: String,
    /// The `IS` test spelling (`INTEGER[2]`, `INTEGER[][2]`).
    test_ty: String,
    init: String,
    other: String,
    len: usize,
    sum: i64,
    store_print: String,
    zero_print: String,
    row_store_print: String,
    literal_in_alt: bool,
    /// Statements that bind computed dimensions before the declaration.
    dim_prelude: String,
}

struct PlaceCode {
    decls: String,
    prelude: String,
    val: String,
    target: Option<String>,
    alternative: bool,
    test_ty: String,
    parameter_open: Option<String>,
    runner_arg: String,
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
            literal_in_alt: true,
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
            literal_in_alt: true,
            dim_prelude: String::new(),
        }
    }
}

/// The setup of a vector value in `place`, with or without its initializer.
#[expect(clippy::too_many_lines, reason = "one arm for each place")]
fn place_code(spec: &Spec, place: &str, with_init: bool) -> Option<PlaceCode> {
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
                if spec.literal_in_alt {
                    format!("LET m AS {ty} OR NULL = {init}")
                } else {
                    format!("LET a0 AS {ty} = {init}\nLET m AS {ty} OR NULL = a0")
                }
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

fn indent(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| format!("    {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn assemble(place: &PlaceCode, body: &str, wrap: bool) -> (String, String) {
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

fn cell(name: String, extra_decls: &str, decls: &str, start: &str, expected: &str) -> Cell {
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

fn product(dims: &[usize]) -> usize {
    dims.iter().product()
}

fn render(values: &[i32], dims: &[usize]) -> String {
    if dims.is_empty() {
        return values.first().map_or_else(String::new, i32::to_string);
    }
    if dims.len() == 1 {
        let items = values
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        return format!("[{items}]");
    }
    let inner_len = product(&dims[1..]);
    let rows = (0..dims[0])
        .map(|row| {
            let start = row * inner_len;
            let slice = if inner_len == 0 {
                &[][..]
            } else {
                &values[start..start + inner_len]
            };
            render(slice, &dims[1..])
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{rows}]")
}

fn dims_for(rank: usize, first: usize) -> Vec<usize> {
    match rank {
        1 => vec![first],
        2 => vec![first, 2],
        _ => vec![first, 2, 2],
    }
}

fn type_spelling(dims: &[usize], open_first: bool, names: bool) -> String {
    let mut text = String::from("INTEGER");
    for (level, dimension) in dims.iter().enumerate() {
        if names && level == 0 {
            text.push_str("[n0]");
        } else if open_first && level == 0 {
            text.push_str("[]");
        } else {
            write!(&mut text, "[{dimension}]").expect("write to a String");
        }
    }
    text
}

fn int_spec(kind: &str, dims: &[usize]) -> Spec {
    let len = product(dims);
    let values: Vec<i32> = (1..=i32::try_from(len).expect("length fits i32")).collect();
    let other: Vec<i32> = values.iter().map(|value| value + 100).collect();
    let zeros = vec![0; len];
    let (ty, open_ty, test_ty, dim_prelude) = match kind {
        "literal" => {
            let literal = type_spelling(dims, false, false);
            let open = type_spelling(dims, true, false);
            (literal.clone(), open, literal, String::new())
        }
        "computed" => {
            let first = dims.first().copied().unwrap_or(0);
            let open = type_spelling(dims, true, false);
            (
                type_spelling(dims, false, true),
                open.clone(),
                open,
                format!("LET n0 AS INTEGER = {first}"),
            )
        }
        "open" => {
            let literal = type_spelling(dims, false, false);
            let open = type_spelling(dims, true, false);
            (literal, open.clone(), open, String::new())
        }
        other => unreachable!("unknown dimension kind {other}"),
    };
    let mut store_values = values.clone();
    if let Some(first) = store_values.first_mut() {
        *first = 99;
    }
    let mut row_values = values.clone();
    if dims.len() >= 2 && dims[0] >= 1 && product(&dims[1..]) >= 1 {
        let row_len = product(&dims[1..]);
        for (offset, slot) in row_values.iter_mut().take(row_len).enumerate() {
            *slot = 9 + i32::try_from(offset).expect("row index fits i32");
        }
    }
    Spec {
        ty,
        open_ty,
        test_ty,
        init: render(&values, dims),
        other: render(&other, dims),
        len,
        sum: values.iter().map(|value| i64::from(*value)).sum(),
        store_print: render(&store_values, dims),
        zero_print: render(&zeros, dims),
        row_store_print: render(&row_values, dims),
        literal_in_alt: true,
        dim_prelude,
    }
}

const KINDS: [&str; 3] = ["literal", "computed", "open"];
const RANKS: [usize; 3] = [1, 2, 3];
const LENGTHS: [usize; 3] = [0, 1, 3];

fn dims_of(rank: usize, length: usize) -> Vec<usize> {
    dims_for(rank, length)
}

fn applicable(op: &str, kind: &str, rank: usize, length: usize) -> bool {
    let dims = dims_of(rank, length);
    let total = product(&dims);
    match op {
        "default" | "assign" | "assign-self" | "store-element" | "store-row" | "return" => {
            if kind == "open" {
                return false;
            }
            if op == "return" && kind != "literal" {
                return false;
            }
        }
        _ => {}
    }
    match op {
        "store-element" => total >= 1,
        "store-row" | "literal-rows" => rank >= 2 && dims[0] >= 1 && product(&dims[1..]) >= 1,
        "destructure" => dims[0] >= 1,
        "return" => kind == "literal",
        _ => true,
    }
}

#[expect(clippy::too_many_lines, reason = "one arm for each operation")]
fn dimension_cell(op: &str, kind: &str, dims: &[usize], tag: &str) -> Option<Cell> {
    let spec = int_spec(kind, dims);
    let name = format!(
        "{tag}{op} / {kind} / rank {} / first {}",
        dims.len(),
        dims[0]
    );
    let place = if kind == "open" { "parameter" } else { "local" };
    if op == "return" {
        let mut p = place_code(&spec, "local", true)?;
        p.prelude = format!("LET v AS {} = {}\nRETURN v", spec.test_ty, spec.init);
        let decls = format!(
            "FUNCTION Make() AS {}\n{}\nEND FUNCTION\n",
            spec.test_ty,
            indent(&p.prelude)
        );
        return Some(cell(name, "", &decls, "PRINT Make()", &spec.init));
    }
    if op == "compare" && place == "parameter" {
        let decls = format!(
            "FUNCTION Same(p AS {}, w AS {}) AS VOID\n    PRINT p = p\n    PRINT p = w\nEND FUNCTION\n",
            spec.open_ty, spec.open_ty
        );
        let start = format!("Same({}, {})", spec.init, spec.other);
        return Some(cell(name, "", &decls, &start, "TRUE\nFALSE"));
    }
    let p = if op == "default" {
        place_code(&spec, place, false)?
    } else {
        place_code(&spec, place, true)?
    };
    let body = match op {
        "declare" | "len" => format!("PRINT LEN({})", p.val),
        "assign" | "assign-self" => {
            let target = p.target.as_ref()?.clone();
            if op == "assign" {
                format!(
                    "LET w AS {} = {}\n{target} = w\nPRINT {}",
                    spec.ty, spec.other, p.val
                )
            } else {
                format!("{target} = {target}\nPRINT {}", p.val)
            }
        }
        "store-element" => {
            let target = p.target.as_ref()?;
            let path = format!("{target}{}", "[0]".repeat(dims.len()));
            format!("{path} = 99\nPRINT {target}")
        }
        "store-row" => {
            let target = p.target.as_ref()?;
            let row_len = product(&dims[1..]);
            let row_values: Vec<i32> = (0..row_len)
                .map(|offset| 9 + i32::try_from(offset).expect("row index fits i32"))
                .collect();
            format!(
                "{target}[0] = {}\nPRINT {target}",
                render(&row_values, &dims[1..])
            )
        }
        "default" | "literal" | "literal-rows" | "print" => format!("PRINT {}", p.val),
        "pass" => {
            let take = format!(
                "FUNCTION Take(v AS {}) AS INTEGER\n    LET total AS INTEGER = 0\n    FOR EACH x IN v\n        total = total + x\n    END FOR\n    RETURN total\nEND FUNCTION\n",
                spec.open_ty
            );
            let (d, s) = assemble(&p, &format!("PRINT Take({})", p.val), true);
            return Some(cell(name, &take, &d, &s, &spec.sum.to_string()));
        }
        "compare" => format!(
            "PRINT {} = {}\nLET w AS {} = {}\nPRINT {} = w",
            p.val, p.val, spec.ty, spec.other, p.val
        ),
        "is" => format!("PRINT {} IS {}", p.val, spec.test_ty),
        "for-each" => format!(
            "LET total AS INTEGER = 0\nFOR EACH x IN {}\n    total = total + x\nEND FOR\nPRINT total",
            p.val
        ),
        "destructure" => {
            let count = dims[0];
            let names = (0..count)
                .map(|index| format!("b{index}"))
                .collect::<Vec<_>>()
                .join(", ");
            if dims.len() == 1 {
                format!("LET [{names}] = {}\nPRINT {names}", p.val)
            } else {
                let print = (0..count)
                    .map(|index| format!("LEN(b{index})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("LET [{names}] = {}\nPRINT {print}", p.val)
            }
        }
        "release" => format!("RELEASE {}\nPRINT \"ok\"", p.val),
        other => unreachable!("unknown operation {other}"),
    };
    let wrap = matches!(
        op,
        "declare"
            | "literal"
            | "literal-rows"
            | "print"
            | "pass"
            | "is"
            | "for-each"
            | "destructure"
            | "len"
            | "store-element"
            | "store-row"
            | "compare"
    );
    let (d, s) = assemble(&p, &body, wrap);
    let expected = match op {
        "declare" | "len" => spec.len.to_string(),
        "default" => spec.zero_print.clone(),
        "assign" => spec.other.clone(),
        "assign-self" | "literal" | "literal-rows" | "print" => spec.init.clone(),
        "store-element" => spec.store_print.clone(),
        "store-row" => spec.row_store_print.clone(),
        "compare" => {
            if spec.len == 0 {
                "TRUE\nTRUE".to_owned()
            } else {
                "TRUE\nFALSE".to_owned()
            }
        }
        "is" => "TRUE".to_owned(),
        "for-each" => spec.sum.to_string(),
        "destructure" => {
            if dims.len() == 1 {
                (1..=dims[0])
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                let rest = product(&dims[1..]).to_string();
                vec![rest; dims[0]].join(" ")
            }
        }
        "release" => "ok".to_owned(),
        other => unreachable!("unknown operation {other}"),
    };
    Some(cell(name, "", &d, &s, &expected))
}

/// The pairwise cover of operations × kinds of dimension × ranks × lengths,
/// plus the zero-in-an-inner-dimension edge cases.
pub fn dimension_cells() -> Vec<Cell> {
    let mut rows = Vec::new();
    for op in OPERATIONS {
        for kind in KINDS {
            for rank in RANKS {
                for length in LENGTHS {
                    if applicable(op, kind, rank, length) {
                        rows.push((*op, kind, rank, length));
                    }
                }
            }
        }
    }
    let key = |row: &(&str, &str, usize, usize), pair: (usize, usize)| -> String {
        let a = row.0;
        format!(
            "{pair:?}:{}:{}",
            match pair.0 {
                0 => a.to_owned(),
                1 => row.1.to_owned(),
                2 => row.2.to_string(),
                _ => row.3.to_string(),
            },
            match pair.1 {
                0 => row.0.to_owned(),
                1 => row.1.to_owned(),
                2 => row.2.to_string(),
                _ => row.3.to_string(),
            }
        )
    };
    let mut uncovered: BTreeSet<String> = BTreeSet::new();
    for row in &rows {
        for pair in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            uncovered.insert(key(row, pair));
        }
    }
    let mut chosen = Vec::new();
    while !uncovered.is_empty() {
        let mut best: Option<(usize, usize, Vec<String>)> = None;
        for (index, row) in rows.iter().enumerate() {
            let covered: Vec<String> = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)]
                .iter()
                .map(|pair| key(row, *pair))
                .filter(|item| uncovered.contains(item))
                .collect();
            if best
                .as_ref()
                .is_none_or(|(_, _, old)| covered.len() > old.len())
            {
                best = Some((covered.len(), index, covered));
            }
        }
        let (count, index, covered) = best.expect("a row covers an uncovered pair");
        assert!(count > 0, "the chosen row covers a new pair");
        for item in covered {
            uncovered.remove(&item);
        }
        chosen.push(rows[index]);
    }
    let mut cells = Vec::new();
    for (op, kind, rank, length) in chosen {
        let dims = dims_of(rank, length);
        if let Some(cell) = dimension_cell(op, kind, &dims, "") {
            cells.push(cell);
        }
    }
    // Zero in an inner dimension: rank 2 and rank 3, literal and computed,
    // where the length is not zero but there is no element to visit.
    for dims in [vec![2, 0], vec![0, 2], vec![3, 0, 2], vec![2, 2, 0]] {
        for kind in ["literal", "computed"] {
            for op in [
                "declare",
                "default",
                "literal",
                "len",
                "print",
                "for-each",
                "destructure",
            ] {
                if op == "destructure" && dims[0] == 0 {
                    continue;
                }
                if let Some(cell) = dimension_cell(op, kind, &dims, "inner zero: ") {
                    cells.push(cell);
                }
            }
        }
    }
    cells
}
