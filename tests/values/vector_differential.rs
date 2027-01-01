// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Differential test of vectors: seeded pseudo-random programs of declarations,
//! assignments, element and row stores, literals, calls, alternatives and loops
//! run on `bni`, static `bnc` and `bnc --dynamic-libraries`, and are compared
//! with a model of the rules of 0.7.md ("Vectors", "Values and copies") written
//! here: assignment copies the elements; a computed length is fixed when the
//! declaration runs; a call reads a copy; a row is a vector value. Every seed
//! is in every failure message, and `bnc` programs run under AddressSanitizer.

use super::support;

use std::fmt::Write as _;

#[cfg(unix)]
use support::matrix::sanitizer_failures;
use support::{
    TestDir,
    matrix::{Cell, run_cell_on_three_modes},
};

const SEEDS: u64 = 24;
const STEPS: usize = 22;

/// xorshift64*: a fixed generator, so a seed always yields the same program.
struct Random(u64);

impl Random {
    fn next(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let value = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        usize::try_from(value % u64::try_from(bound).expect("bound fits u64")).expect("fits usize")
    }

    fn value(&mut self) -> i64 {
        i64::try_from(self.next(50)).expect("value fits i64") + 1
    }
}

fn render_one(values: &[i64]) -> String {
    let items = values
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{items}]")
}

fn render_two(rows: &[Vec<i64>]) -> String {
    let items = rows
        .iter()
        .map(|row| render_one(row))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{items}]")
}

/// The values of the ten vectors and the alternative, and the output.
struct Model {
    one: [Vec<i64>; 4],
    two: [Vec<Vec<i64>>; 2],
    alt: Option<Vec<i64>>,
    output: String,
}

impl Model {
    fn print_step(&mut self, step: usize) {
        let _ = writeln!(self.output, "step {step}");
        let line = self
            .one
            .iter()
            .map(|value| render_one(value))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(self.output, "{line}");
        let line = self
            .two
            .iter()
            .map(|value| render_two(value))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(self.output, "{line}");
        if let Some(value) = &self.alt {
            let _ = writeln!(self.output, "{}", render_one(value));
        }
    }
}

const ONE_NAMES: [&str; 4] = ["a", "b", "c", "v"];
const TWO_NAMES: [&str; 2] = ["g", "h"];

fn literal(values: &[i64]) -> String {
    render_one(values)
}

/// One program, the model's output for it, and its seed.
#[expect(clippy::too_many_lines, reason = "one arm for each statement")]
fn program(seed: u64) -> (String, String) {
    let mut random = Random(
        seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(0xD1B5_4A32_D192_ED03)
            | 1,
    );
    let initial_one =
        |random: &mut Random| -> Vec<i64> { (0..3).map(|_| random.value()).collect() };
    let a0 = initial_one(&mut random);
    let b0 = initial_one(&mut random);
    let c0 = initial_one(&mut random);
    let v0 = initial_one(&mut random);
    let g0 = vec![initial_one(&mut random), initial_one(&mut random)];
    let h0 = vec![initial_one(&mut random), initial_one(&mut random)];
    let alt0 = initial_one(&mut random);
    let mut model = Model {
        one: [a0, b0, c0, v0],
        two: [g0, h0],
        alt: Some(alt0),
        output: String::new(),
    };
    let mut body = String::from("    LET n AS INTEGER = 3\n");
    for (slot, values) in model.one.iter().enumerate() {
        let name = ONE_NAMES[slot];
        if slot == 3 {
            let _ = writeln!(body, "    LET v AS INTEGER[n] = {}", literal(values));
        } else {
            let _ = writeln!(body, "    LET {name} AS INTEGER[3] = {}", literal(values));
        }
    }
    for (slot, rows) in model.two.iter().enumerate() {
        let name = TWO_NAMES[slot];
        let _ = writeln!(
            body,
            "    LET {name} AS INTEGER[2][3] = {}",
            render_two(rows)
        );
    }
    let _ = writeln!(
        body,
        "    LET m AS INTEGER[3] OR NULL = {}",
        literal(model.alt.as_ref().expect("initial alternative"))
    );
    let _ = write!(
        body,
        "    PRINT \"step 0\"\n    PRINT a, b, c, v\n    PRINT g, h\n    IF m IS INTEGER[3] THEN\n        PRINT m\n    END IF\n"
    );
    model.print_step(0);
    for step in 1..=STEPS {
        match random.next(15) {
            0 => {
                // Whole-vector literal into a 1-D slot.
                let target = random.next(4);
                let values: Vec<i64> = (0..3).map(|_| random.value()).collect();
                let _ = writeln!(body, "    {} = {}", ONE_NAMES[target], literal(&values));
                model.one[target] = values;
            }
            1 => {
                // Whole-vector assignment between 1-D slots (a copy).
                let target = random.next(3);
                let source = random.next(3);
                let _ = writeln!(body, "    {} = {}", ONE_NAMES[target], ONE_NAMES[source]);
                let values = model.one[source].clone();
                model.one[target] = values;
            }
            2 => {
                // Element store.
                let target = random.next(4);
                let index = random.next(3);
                let value = random.value();
                let _ = writeln!(body, "    {}[{index}] = {value}", ONE_NAMES[target]);
                model.one[target][index] = value;
            }
            3 => {
                // Element store in a row of a two-dimensional vector.
                let target = random.next(2);
                let row = random.next(2);
                let column = random.next(3);
                let value = random.value();
                let _ = writeln!(body, "    {}[{row}][{column}] = {value}", TWO_NAMES[target]);
                model.two[target][row][column] = value;
            }
            4 => {
                // Row store from a literal.
                let target = random.next(2);
                let row = random.next(2);
                let values: Vec<i64> = (0..3).map(|_| random.value()).collect();
                let _ = writeln!(
                    body,
                    "    {}[{row}] = {}",
                    TWO_NAMES[target],
                    literal(&values)
                );
                model.two[target][row] = values;
            }
            5 => {
                // Row store from another matrix's row (a copy).
                let target = random.next(2);
                let row = random.next(2);
                let source = random.next(2);
                let source_row = random.next(2);
                let _ = writeln!(
                    body,
                    "    {}[{row}] = {}[{source_row}]",
                    TWO_NAMES[target], TWO_NAMES[source]
                );
                let values = model.two[source][source_row].clone();
                model.two[target][row] = values;
            }
            6 => {
                // Whole-matrix assignment.
                let target = random.next(2);
                let source = random.next(2);
                let _ = writeln!(body, "    {} = {}", TWO_NAMES[target], TWO_NAMES[source]);
                let rows = model.two[source].clone();
                model.two[target] = rows;
            }
            7 => {
                // Vector literal of rows, exchanging or copying rows.
                let keep = random.next(2) == 0;
                if keep {
                    let _ = writeln!(body, "    h = [g[1], g[0]]");
                    model.two[1] = vec![model.two[0][1].clone(), model.two[0][0].clone()];
                } else {
                    let _ = writeln!(body, "    h = [g[0], g[1]]");
                    let rows = model.two[0].clone();
                    model.two[1] = rows;
                }
            }
            8 => {
                // Alternative receives a copy of a slot, or NULL.
                if random.next(4) == 0 {
                    let _ = writeln!(body, "    m = NULL");
                    model.alt = None;
                } else {
                    let source = random.next(3);
                    let _ = writeln!(body, "    m = {}", ONE_NAMES[source]);
                    model.alt = Some(model.one[source].clone());
                }
            }
            9 => {
                // Alternative member copied into a slot when it holds one.
                let target = random.next(3);
                let _ = writeln!(
                    body,
                    "    IF m IS INTEGER[3] THEN\n        {} = m\n    END IF",
                    ONE_NAMES[target]
                );
                if let Some(value) = &model.alt {
                    model.one[target].clone_from(value);
                }
            }
            10 => {
                // Call: the callee increments a copy of its argument.
                let target = random.next(3);
                let source = random.next(3);
                let _ = writeln!(
                    body,
                    "    {} = Identity({})",
                    ONE_NAMES[target], ONE_NAMES[source]
                );
                let mut result = model.one[source].clone();
                result[0] += 1;
                model.one[target] = result;
            }
            11 => {
                // Call an open parameter: the sum is printed by the caller.
                let source = random.next(4);
                let _ = writeln!(body, "    PRINT Sum({})", ONE_NAMES[source]);
                let sum: i64 = model.one[source].iter().sum();
                let _ = writeln!(model.output, "{sum}");
            }
            12 => {
                // Loop over the indices of a slot.
                let target = random.next(4);
                let _ = writeln!(
                    body,
                    "    FOR i AS INTEGER = 0 TO 2\n        {}[i] = {}[i] + 1\n    END FOR",
                    ONE_NAMES[target], ONE_NAMES[target]
                );
                for value in &mut model.one[target] {
                    *value += 1;
                }
            }
            13 => {
                // FOR EACH prints every element in order.
                let target = random.next(4);
                let _ = writeln!(
                    body,
                    "    FOR EACH item IN {}\n        PRINT item\n    END FOR",
                    ONE_NAMES[target]
                );
                for value in &model.one[target] {
                    let _ = writeln!(model.output, "{value}");
                }
            }
            _ => {
                // Read through the narrowed alternative.
                let _ = writeln!(
                    body,
                    "    IF m IS INTEGER[3] THEN\n        PRINT First(m)\n    END IF"
                );
                if let Some(value) = &model.alt {
                    let _ = writeln!(model.output, "{}", value[0]);
                }
            }
        }
        let _ = writeln!(body, "    PRINT \"step {step}\"");
        let _ = writeln!(body, "    PRINT a, b, c, v");
        let _ = writeln!(body, "    PRINT g, h");
        let _ = writeln!(
            body,
            "    IF m IS INTEGER[3] THEN\n        PRINT m\n    END IF"
        );
        model.print_step(step);
    }
    let functions = "FUNCTION Identity(x AS INTEGER[3]) AS INTEGER[3]\n    LET y AS INTEGER[3] = x\n    y[0] = y[0] + 1\n    RETURN y\nEND FUNCTION\n\nFUNCTION Sum(x AS INTEGER[]) AS INTEGER\n    LET total AS INTEGER = 0\n    FOR EACH item IN x\n        total = total + item\n    END FOR\n    RETURN total\nEND FUNCTION\n\nFUNCTION First(x AS INTEGER[]) AS INTEGER\n    RETURN x[0]\nEND FUNCTION\n\n";
    let source = format!("{functions}\nFUNCTION Start() AS VOID\n{body}END FUNCTION\n");
    (source, model.output)
}

#[test]
fn random_vector_programs_match_the_model_on_both_backends() {
    let directory = TestDir::new("vector-differential").expect("create test directory");
    let mut failures = Vec::new();
    let mut cells = Vec::new();
    for seed in 0..SEEDS {
        let (source, expected) = program(seed);
        let cell = Cell {
            name: format!("seed {seed}"),
            source,
            expected,
        };
        let outcomes = run_cell_on_three_modes(
            &cell,
            &directory,
            usize::try_from(seed).expect("seed fits usize"),
        );
        for (mode, outcome) in ["bni", "bnc", "bnc dynamic"].iter().zip(outcomes) {
            if let Err(reason) = outcome {
                failures.push(format!("seed {seed} ({mode}): {reason}\n{}", cell.source));
            }
        }
        cells.push(cell);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    #[cfg(unix)]
    {
        let sanitizer = sanitizer_failures(&cells, "vector-differential-asan");
        assert!(
            sanitizer.is_empty(),
            "seed in every sanitizer failure:\n{}",
            sanitizer.join("\n")
        );
    }
}

/// A sanitized run that stops is reported with its seed name. The stop here is
/// the check of the runtime; `vector_matrix` plants the read that only
/// `AddressSanitizer` sees.
#[cfg(unix)]
#[test]
fn a_planted_use_after_release_is_stopped_by_the_runtime_with_its_seed() {
    let planted = Cell {
        name: "seed planted-use-after-release".to_owned(),
        source: "CLASS Box\n    PUBLIC n AS INTEGER = 7\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION DESTRUCTOR()\n        PRINT \"free\"\n    END FUNCTION\nEND CLASS\n\nFUNCTION Start() AS VOID\n    LET b AS Box = NEW Box()\n    RELEASE b\n    PRINT b.n\nEND FUNCTION\n".to_owned(),
        expected: "free\n7\n".to_owned(),
    };
    let failures = sanitizer_failures(&[planted], "vector-planted-asan");
    assert!(!failures.is_empty(), "the planted release is not silent");
    let report = failures.join("\n");
    assert!(
        report.contains("seed planted-use-after-release"),
        "the seed is in the failure: {report}"
    );
    assert!(
        report.contains("USE_AFTER_RELEASE"),
        "the planted use after release is named: {report}"
    );
}
