// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The cells of the vector conformance matrix over the kinds of dimension
//! (literal, computed and open), the ranks and the lengths, zero included.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::matrix::Cell;
use super::vector_cells::{OPERATIONS, Spec, assemble, cell, indent, place_code};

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
