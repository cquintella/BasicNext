// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The interpreter runs real BN programs: each source is loaded, analysed,
//! lowered and validated by the frontend, then executed here, and the test
//! asserts the exit status and the text the program prints.

use std::collections::BTreeMap;
use std::path::PathBuf;

use bn_frontend::frontend_session::FrontendSession;
use bn_frontend::lowering::lower_graph_validated;
use bn_frontend::module_graph::load_with_overlays;
use bn_frontend::semantic::analyze_modules;

use crate::{HostEnv, Value, execute_validated_with_host};

/// What a program did: its exit status (or the runtime diagnostic code) and
/// everything it printed.
struct Outcome {
    status: Result<u8, String>,
    stdout: String,
}

fn execute(source: &str, arguments: &[&str], input: &str) -> Outcome {
    let (source, arguments, input) = (
        source.to_string(),
        arguments
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        input.to_string(),
    );
    crate::spawn_program_thread("program-test", move || {
        execute_here(&source, &arguments, &input)
    })
    .expect("program thread")
    .join()
    .expect("program thread finished")
}

fn compile(source: &str) -> bn_ir::ValidatedModule {
    let entry = PathBuf::from("/virtual/main.bn");
    let overlays = BTreeMap::from([(entry.clone(), source.to_string())]);
    let mut session = FrontendSession::default();
    let graph = load_with_overlays(&entry, &mut session, &overlays).expect("load the program");
    let models = analyze_modules(&graph).expect("analyze the program");
    lower_graph_validated(&graph, &models).expect("lower the program")
}

fn execute_here(source: &str, arguments: &[String], input: &str) -> Outcome {
    let validated = compile(source);
    let host = HostEnv::sandbox(arguments.to_vec());
    let mut output = Vec::new();
    let status = execute_validated_with_host(&validated, &mut input.as_bytes(), &mut output, &host)
        .map_err(|diagnostic| diagnostic.code.to_string());
    Outcome {
        status,
        stdout: String::from_utf8(output).expect("UTF-8 output"),
    }
}

fn example(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn run_example(name: &str) -> String {
    let outcome = execute(&example(name), &[], "");
    assert_eq!(outcome.status, Ok(0), "{name}\n{}", outcome.stdout);
    outcome.stdout
}

fn assert_lines(name: &str, output: &str, expected: &[&str]) {
    for line in expected {
        assert!(
            output.lines().any(|actual| actual == *line),
            "{name}: line {line:?} missing from\n{output}"
        );
    }
}

#[test]
fn the_factorial_example_prints_ten_factorial() {
    assert_lines(
        "factorial",
        &run_example("factorial.bn"),
        &["Factorial of  10  is  3628800"],
    );
}

#[test]
fn the_arithmetic_example_applies_each_compound_operator() {
    assert_lines(
        "arithmetic",
        &run_example("arithmetic.bn"),
        &[
            "n = 10",
            "n += 3 -> 13",
            "n -= 2 -> 11",
            "n *= 2 -> 22",
            "n = n DIV 2 -> 11",
            "n %= 3 -> 2",
            "x / y = 4.0",
            "x ** 3 = 8.0",
        ],
    );
}

#[test]
fn the_type_test_example_has_no_failing_check() {
    let output = run_example("type_test.bn");
    assert!(
        output.lines().any(|line| line.starts_with("PASS")),
        "{output}"
    );
    assert!(!output.contains("FAIL"), "{output}");
}

#[test]
fn the_variables_example_prints_the_range_of_each_type() {
    assert_lines(
        "variables",
        &run_example("variables.bn"),
        &[
            "BYTE, MIN:  0  MAX:  255",
            "INT8, MIN:  -128  MAX:  127",
            "INT32, MIN:  -2147483648  MAX:  2147483647",
            "UINT64, MIN:  0  MAX:  18446744073709551615",
            "BOOLEAN:  FALSE TRUE",
        ],
    );
}

#[test]
fn the_conversions_example_widens_narrows_and_prints_special_floats() {
    assert_lines(
        "conversions",
        &run_example("conversions.bn"),
        &[
            "to float 7.0",
            "truncate 3 -3",
            "special NAN INF -INF",
            "items: 7, ratio: 0.25",
        ],
    );
}

#[test]
fn the_objects_example_dispatches_to_each_subclass() {
    assert_lines(
        "objects",
        &run_example("objects.bn"),
        &["Alien 1 at 10 3", "Scout 2 at 10 3"],
    );
}

#[test]
fn the_linear_collections_example_pops_in_lifo_and_dequeues_in_fifo_order() {
    assert_lines(
        "linear_collections",
        &run_example("linear_collections.bn"),
        &[
            "Count:  3",
            "Pop ->  30 ; now the top is 20.",
            "Pop on an empty stack ->  NULL",
            "Dequeue ->  10 ; now 20 is first.",
        ],
    );
}

#[test]
fn the_string_class_example_searches_trims_and_tokenizes() {
    assert_lines(
        "string_class",
        &run_example("string_class.bn"),
        &[
            "Len= 18",
            "Contains world?  TRUE",
            "Trimmed= hello,world,bn",
            "empty sep -> NULL (ok)",
        ],
    );
}

#[test]
fn the_control_flow_example_runs_every_loop_form() {
    assert_lines(
        "control-flow",
        &run_example("control-flow.bn"),
        &[
            "score 80-89: B",
            "w final: 7 w_sum (skip 3, stop at 7): 18",
            "r final: 6 r_sum (skip 2, stop at 6): 13",
            "for 1 to 5 sum: 15",
        ],
    );
}

#[test]
fn a_start_that_returns_a_value_is_the_exit_status() {
    let outcome = execute(
        "FUNCTION Start() AS INTEGER\n    RETURN 5\nEND FUNCTION\n",
        &[],
        "",
    );
    assert_eq!(outcome.status, Ok(5));
}

#[test]
fn a_division_by_zero_is_a_runtime_error_with_its_code() {
    let source = "FUNCTION Start() AS INTEGER\n    LET zero AS INTEGER = 0\n    RETURN 1 DIV zero\nEND FUNCTION\n";
    let outcome = execute(source, &[], "");
    assert_eq!(outcome.status, Err("DIVISION_BY_ZERO".to_string()));
}

fn run_example_with_input(name: &str, input: &str) -> String {
    let outcome = execute(&example(name), &[], input);
    assert_eq!(outcome.status, Ok(0), "{name}\n{}", outcome.stdout);
    outcome.stdout
}

#[test]
fn the_shortest_path_example_finds_the_cheapest_route() {
    assert_lines("shortest_path", &run_example("shortest_path.bn"), &["6"]);
}

#[test]
fn the_huffman_example_assigns_shorter_codes_to_commoner_letters() {
    assert_lines(
        "huffman",
        &run_example("huffman.bn"),
        &[
            "Huffman codes for  BANANA",
            "B :  10  (frequency  1 )",
            "A :  0  (frequency  3 )",
            "N :  11  (frequency  2 )",
        ],
    );
}

#[test]
fn every_string_search_example_finds_the_pattern_at_index_ten() {
    for name in ["kmp.bn", "boyer-moore.bn", "rabin-karp.bn"] {
        assert_lines(
            name,
            &run_example(name),
            &["Encontrado padrao no indice  10"],
        );
    }
    assert_lines(
        "naive_search",
        &run_example("naive_search.bn"),
        &["Padrao encontrado no indice: 10"],
    );
}

#[test]
fn the_temperature_factories_release_each_object_when_the_program_ends() {
    assert_lines(
        "temperature-factories",
        &run_example("temperature-factories.bn"),
        &[
            "100.0",
            "37.0",
            "0.0",
            "released 0.0",
            "released 37.0",
            "released 100.0",
        ],
    );
}

#[test]
fn the_edit_distance_examples_read_two_words_from_input() {
    let levenshtein = run_example_with_input("levenshtein.bn", "kitten\nsitting\n");
    assert_lines("levenshtein", &levenshtein, &["Distance:  3"]);
    let edit = run_example_with_input("edit_distance.bn", "kitten\nsitting\n");
    assert_lines(
        "edit_distance",
        &edit,
        &["Distance between  kitten  and  sitting :  3"],
    );
}

#[test]
fn the_math_examples_have_no_failing_check() {
    for name in ["bnmath_tour.bn", "math_expressions.bn"] {
        let output = run_example(name);
        assert!(
            output.lines().any(|line| line.starts_with("PASS")),
            "{name}"
        );
        assert!(!output.contains("FAIL"), "{name}\n{output}");
    }
}

fn assert_passes(label: &str, source: &str) {
    let outcome = execute(source, &[], "");
    assert_eq!(
        outcome.status,
        Ok(0),
        "{label}: a check failed (its exit code names which)\n{}",
        outcome.stdout
    );
}

#[test]
fn structs_are_values_copied_on_assignment_and_held_in_vectors() {
    assert_passes(
        "structs",
        "EXPORT STRUCT Point\n    X AS FLOAT = 0.0\n    Y AS FLOAT = 0.0\nEND STRUCT\n\n\
FUNCTION Start() AS INTEGER\n\
    LET origin AS Point\n\
    origin.X = 3.0\n\
    LET copy AS Point = origin\n\
    copy.X = 9.0\n\
    IF origin.X <> 3.0 THEN\n        RETURN 1\n    END IF\n\
    LET points AS Point[2] = [origin, copy]\n\
    points[1].Y = 4.0\n\
    IF points[1].Y <> 4.0 OR points[0].X <> 3.0 THEN\n        RETURN 2\n    END IF\n\
    IF copy.Y <> 0.0 THEN\n        RETURN 3\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn virtual_and_interface_calls_select_the_override_of_the_runtime_class() {
    assert_passes(
        "dispatch",
        "INTERFACE Valued\n    FUNCTION Value() AS INTEGER\nEND INTERFACE\n\n\
CLASS Base IMPLEMENTS Valued\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n\n    PUBLIC FUNCTION Value() AS INTEGER\n        RETURN 1\n    END FUNCTION\nEND CLASS\n\n\
CLASS Twice EXTENDS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n        SUPER()\n    END FUNCTION\n\n    PUBLIC OVERRIDE FUNCTION Value() AS INTEGER\n        RETURN SUPER.Value() * 2\n    END FUNCTION\nEND CLASS\n\n\
FUNCTION Start() AS INTEGER\n\
    LET plain AS Base = NEW Base()\n\
    LET doubled AS Base = NEW Twice()\n\
    IF plain.Value() <> 1 THEN\n        RETURN 1\n    END IF\n\
    IF doubled.Value() <> 2 THEN\n        RETURN 2\n    END IF\n\
    LET through AS Valued = doubled\n\
    IF through.Value() <> 2 THEN\n        RETURN 3\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn a_constructor_and_a_destructor_run_once_each_and_statics_are_shared() {
    let source = "CLASS Counter\n    PUBLIC STATIC created AS INTEGER = 0\n    PRIVATE value AS INTEGER = 0\n\n\
    PUBLIC FUNCTION CONSTRUCTOR(initial AS INTEGER)\n        SELF.value = initial\n        Counter.created += 1\n    END FUNCTION\n\n\
    PUBLIC FUNCTION DESTRUCTOR()\n        PRINT \"released\", SELF.value\n    END FUNCTION\n\n\
    PUBLIC FUNCTION Value() AS INTEGER\n        RETURN SELF.value\n    END FUNCTION\nEND CLASS\n\n\
FUNCTION Start() AS INTEGER\n    LET a AS Counter = NEW Counter(4)\n    LET b AS Counter = NEW Counter(5)\n    IF Counter.created <> 2 THEN\n        RETURN 1\n    END IF\n    IF a.Value() + b.Value() <> 9 THEN\n        RETURN 2\n    END IF\n    RETURN 0\nEND FUNCTION\n";
    let outcome = execute(source, &[], "");
    assert_eq!(outcome.status, Ok(0), "{}", outcome.stdout);
    assert_lines(
        "destructors",
        &outcome.stdout,
        &["released 4", "released 5"],
    );
}

#[test]
fn a_value_that_may_be_an_error_or_null_is_tested_with_is() {
    assert_passes(
        "alternatives",
        "FUNCTION Half(n AS INTEGER) AS INTEGER OR Error\n    IF n % 2 <> 0 THEN\n        LET refused AS STRING OR Error = CHAR(-1)\n        IF refused IS Error THEN\n            RETURN refused\n        END IF\n    END IF\n    RETURN n DIV 2\nEND FUNCTION\n\n\
FUNCTION Pick(flag AS BOOLEAN) AS STRING OR NULL\n    IF flag THEN\n        RETURN \"yes\"\n    END IF\n    RETURN NULL\nEND FUNCTION\n\n\
FUNCTION Start() AS INTEGER\n\
    LET even AS INTEGER OR Error = Half(8)\n\
    IF even IS Error THEN\n        RETURN 1\n    END IF\n\
    IF even <> 4 THEN\n        RETURN 2\n    END IF\n\
    LET odd AS INTEGER OR Error = Half(7)\n\
    IF NOT (odd IS Error) THEN\n        RETURN 3\n    END IF\n\
    IF odd.Code <= 0 THEN\n        RETURN 4\n    END IF\n\
    LET yes AS STRING OR NULL = Pick(TRUE)\n\
    IF yes IS NULL THEN\n        RETURN 5\n    END IF\n\
    LET no AS STRING OR NULL = Pick(FALSE)\n\
    IF NOT (no IS NULL) THEN\n        RETURN 6\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn integer_arithmetic_wraps_nowhere_and_traps_on_overflow() {
    let overflow = "FUNCTION Start() AS INTEGER\n    LET big AS INT32 = 2147483647\n    LET one AS INT32 = 1\n    LET sum AS INT32 = big + one\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(
        execute(overflow, &[], "").status,
        Err("NUMERIC_OVERFLOW".to_string())
    );
    assert_passes(
        "bit operations",
        "FUNCTION Start() AS INTEGER\n    IF (12 AND 10) <> 8 THEN\n        RETURN 1\n    END IF\n    IF (12 OR 3) <> 15 THEN\n        RETURN 2\n    END IF\n    IF (6 XOR 3) <> 5 THEN\n        RETURN 3\n    END IF\n    IF (1 SHL 4) <> 16 THEN\n        RETURN 4\n    END IF\n    IF (256 SHR 4) <> 16 THEN\n        RETURN 5\n    END IF\n    IF 17 % 5 <> 2 THEN\n        RETURN 6\n    END IF\n    IF 2 ** 10 <> 1024 THEN\n        RETURN 7\n    END IF\n    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn string_operations_index_slice_compare_and_convert() {
    assert_passes(
        "strings",
        "FUNCTION Start() AS INTEGER\n\
    LET text AS STRING = \"Basic Next\"\n\
    IF LEN(text) <> 10 THEN\n        RETURN 1\n    END IF\n\
    IF text[0] <> \"B\" THEN\n        RETURN 2\n    END IF\n\
    IF text + \"!\" <> \"Basic Next!\" THEN\n        RETURN 3\n    END IF\n\
    IF NOT (\"apple\" < \"banana\") THEN\n        RETURN 4\n    END IF\n\
    LET code AS INTEGER OR Error = ASC(\"B\")\n\
    IF code IS Error THEN\n        RETURN 5\n    END IF\n\
    IF code <> 66 THEN\n        RETURN 6\n    END IF\n\
    LET letter AS STRING OR Error = CHAR(67)\n\
    IF letter IS Error THEN\n        RETURN 7\n    END IF\n\
    IF letter <> \"C\" THEN\n        RETURN 8\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn heap_regions_are_written_read_and_released() {
    assert_passes(
        "regions",
        "FUNCTION Start() AS INTEGER\n\
    LET cells AS POINTER TO INTEGER[] = NEW INTEGER[4]\n\
    LET index AS INTEGER = 0\n\
    WHILE index < 4\n        cells[index] = index * index\n        index += 1\n    END WHILE\n\
    IF cells[3] <> 9 OR LEN(cells) <> 4 THEN\n        RETURN 1\n    END IF\n\
    RELEASE cells\n\
    RETURN 0\nEND FUNCTION\n",
    );
    let out_of_range = "FUNCTION Start() AS INTEGER\n    LET cells AS POINTER TO INTEGER[] = NEW INTEGER[2]\n    LET index AS INTEGER = 5\n    cells[index] = 1\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(
        execute(out_of_range, &[], "").status,
        Err("INDEX_OUT_OF_BOUNDS".to_string())
    );
}

#[test]
fn nested_and_fixed_vectors_index_in_every_dimension() {
    assert_passes(
        "vectors",
        "FUNCTION Start() AS INTEGER\n\
    LET matrix AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 6]]\n\
    IF matrix[1][2] <> 6 OR LEN(matrix) <> 6 OR LEN(matrix[0]) <> 3 THEN\n        RETURN 1\n    END IF\n\
    matrix[0][1] = 20\n\
    LET row AS INTEGER[3] = matrix[0]\n\
    row[0] = 99\n\
    IF matrix[0][0] <> 1 OR matrix[0][1] <> 20 THEN\n        RETURN 2\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn function_values_close_over_nothing_and_are_called_through_a_variable() {
    assert_passes(
        "function values",
        "FUNCTION Double(value AS INTEGER) AS INTEGER\n    RETURN value * 2\nEND FUNCTION\n\n\
FUNCTION Apply(f AS FUNCTION(INTEGER) AS INTEGER, v AS INTEGER) AS INTEGER\n    RETURN f(v)\nEND FUNCTION\n\n\
FUNCTION Start() AS INTEGER\n    LET transform AS FUNCTION(INTEGER) AS INTEGER = Double\n    IF transform(21) <> 42 THEN\n        RETURN 1\n    END IF\n    IF Apply(Double, 5) <> 10 THEN\n        RETURN 2\n    END IF\n    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn runaway_recursion_is_a_stack_overflow_diagnostic_not_a_crash() {
    let source = "FUNCTION Down(n AS INTEGER) AS INTEGER\n    RETURN Down(n + 1) + 1\nEND FUNCTION\n\nFUNCTION Start() AS INTEGER\n    RETURN Down(0)\nEND FUNCTION\n";
    assert_eq!(
        execute(source, &[], "").status,
        Err("STACK_OVERFLOW".to_string())
    );
}

#[test]
fn dates_times_timestamps_and_zones_parse_format_and_convert() {
    let source = "FUNCTION Start() AS VOID\n\
    LET ts AS TIMESTAMP = Timestamp.Parse(\"2024-03-10T12:30:45.250Z\")\n\
    LET off AS TIMESTAMP = Timestamp.Parse(\"2024-03-10T12:30:45+02:00\")\n\
    PRINT Timestamp.Format(ts), Timestamp.Format(off)\n\
    LET d AS DATE = Date.Parse(\"2024-03-10\")\n\
    LET t AS TIME = Time.Parse(\"12:30:45.250\")\n\
    PRINT d, t\n\
    LET ny AS TIMEZONE = TimeZone.Parse(\"America/New_York\")\n\
    LET july AS TIMESTAMP = Timestamp.Parse(\"2024-07-01T12:00:00Z\")\n\
    PRINT TimeZone.Offset(ny, july), TimeZone.IsDST(ny, july), Timestamp.AtZone(july, ny)\n\
    PRINT Timestamp.FromLocal(Date.Parse(\"2024-07-01\"), Time.Parse(\"08:00:00.000\"), ny) = july\n\
    PRINT d = Date.Parse(\"2024-03-10\"), t = Time.Parse(\"12:30:45.250\"), ts > off, off < ts\n\
END FUNCTION\n";
    let outcome = execute(source, &[], "");
    assert_eq!(outcome.status, Ok(0), "{}", outcome.stdout);
    assert_lines(
        "temporal",
        &outcome.stdout,
        &[
            "2024-03-10T12:30:45.250Z 2024-03-10T10:30:45.000Z",
            "2024-03-10 12:30:45.250",
            "-14400 TRUE 2024-07-01T08:00:00.000-04:00",
            "TRUE",
            "TRUE TRUE TRUE TRUE",
        ],
    );
}

#[test]
fn an_invalid_date_time_or_zone_is_a_runtime_error_with_its_code() {
    for (call, code) in [
        ("Date.Parse(\"2024-13-40\")", "INVALID_DATE"),
        ("Time.Parse(\"25:61:61.000\")", "INVALID_TIME"),
        ("TimeZone.Parse(\"not a zone\")", "INVALID_TIMEZONE"),
        (
            "TimeZone.Offset(TimeZone.Parse(\"Not/AZone\"), Timestamp.Parse(\"2024-07-01T12:00:00Z\"))",
            "INVALID_TIMEZONE",
        ),
        ("Timestamp.Parse(\"yesterday\")", "PARSE_ERROR"),
    ] {
        let source = format!("FUNCTION Start() AS VOID\n    PRINT {call}\nEND FUNCTION\n");
        assert_eq!(
            execute(&source, &[], "").status,
            Err(code.to_string()),
            "{call}"
        );
    }
}

#[test]
fn comparisons_cover_numbers_floats_strings_booleans_and_nan() {
    assert_passes(
        "compare",
        "FUNCTION Start() AS INTEGER\n\
    LET notNumber AS FLOAT = NAN\n\
    IF notNumber = notNumber THEN\n        RETURN 1\n    END IF\n\
    IF NOT (notNumber <> notNumber) THEN\n        RETURN 2\n    END IF\n\
    IF notNumber < 1.0 OR notNumber > 1.0 THEN\n        RETURN 3\n    END IF\n\
    IF NOT (1 < 2 AND 2 <= 2 AND 3 > 2 AND 3 >= 3 AND 3 <> 4) THEN\n        RETURN 4\n    END IF\n\
    IF NOT (1.5 < 2.5 AND -INF < INF) THEN\n        RETURN 5\n    END IF\n\
    IF NOT (\"a\" < \"b\" AND \"b\" > \"a\" AND \"abc\" <= \"abc\" AND \"abd\" > \"abc\") THEN\n        RETURN 6\n    END IF\n\
    IF NOT (TRUE <> FALSE AND TRUE = TRUE) THEN\n        RETURN 7\n    END IF\n\
    LET small AS INT8 = -5\n    LET wide AS INT64 = -5\n    IF small <> wide THEN\n        RETURN 8\n    END IF\n\
    LET unsigned AS UINT64 = 18446744073709551615\n    IF unsigned <= 0 THEN\n        RETURN 9\n    END IF\n\
    IF NOT (1 = 1.0) THEN\n        RETURN 10\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn objects_compare_by_identity_and_null_is_only_equal_to_null() {
    assert_passes(
        "identity",
        "CLASS Box\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n\n\
FUNCTION Start() AS INTEGER\n\
    LET a AS Box = NEW Box()\n    LET b AS Box = NEW Box()\n    LET alias AS Box = a\n\
    IF a = b THEN\n        RETURN 1\n    END IF\n\
    IF a <> alias THEN\n        RETURN 2\n    END IF\n\
    LET none AS Box OR NULL = NULL\n\
    IF NOT (none IS NULL) THEN\n        RETURN 3\n    END IF\n\
    LET some AS Box OR NULL = a\n\
    IF some IS NULL THEN\n        RETURN 4\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn inheritance_shares_fields_and_statics_and_constructors_chain_to_the_base() {
    assert_passes(
        "inheritance",
        "CLASS Animal\n    PROTECTED legs AS INTEGER = 0\n    PUBLIC STATIC kinds AS INTEGER = 0\n\n\
    PUBLIC FUNCTION CONSTRUCTOR(legs AS INTEGER)\n        SELF.legs = legs\n        Animal.kinds += 1\n    END FUNCTION\n\n\
    PUBLIC FUNCTION Legs() AS INTEGER\n        RETURN SELF.legs\n    END FUNCTION\nEND CLASS\n\n\
CLASS Bird EXTENDS Animal\n    PRIVATE wings AS INTEGER = 2\n\n\
    PUBLIC FUNCTION CONSTRUCTOR()\n        SUPER(2)\n    END FUNCTION\n\n\
    PUBLIC FUNCTION Limbs() AS INTEGER\n        RETURN SELF.legs + SELF.wings\n    END FUNCTION\nEND CLASS\n\n\
FUNCTION Start() AS INTEGER\n\
    LET bird AS Bird = NEW Bird()\n    LET dog AS Animal = NEW Animal(4)\n\
    IF bird.Legs() <> 2 OR bird.Limbs() <> 4 OR dog.Legs() <> 4 THEN\n        RETURN 1\n    END IF\n\
    IF Animal.kinds <> 2 THEN\n        RETURN 2\n    END IF\n\
    LET asAnimal AS Animal = bird\n\
    IF asAnimal.Legs() <> 2 THEN\n        RETURN 3\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn loops_and_branches_run_every_form_with_break_continue_and_steps() {
    assert_passes(
        "control flow",
        "FUNCTION Start() AS INTEGER\n\
    LET sum AS INTEGER = 0\n\
    FOR i AS INTEGER = 1 TO 10 STEP 3\n        sum += i\n    END FOR\n\
    IF sum <> 22 THEN\n        RETURN 1\n    END IF\n\
    LET down AS INTEGER = 0\n\
    FOR i AS INTEGER = 5 TO 1 STEP -2\n        down = down * 10 + i\n    END FOR\n\
    IF down <> 531 THEN\n        RETURN 2\n    END IF\n\
    LET n AS INTEGER = 0\n\
    REPEAT\n        n += 1\n    UNTIL n >= 4\n    END REPEAT\n\
    IF n <> 4 THEN\n        RETURN 3\n    END IF\n\
    LET w AS INTEGER = 0\n\
    WHILE TRUE\n        w += 1\n        IF w = 2 THEN\n            CONTINUE WHILE\n        END IF\n        IF w > 5 THEN\n            EXIT WHILE\n        END IF\n    END WHILE\n\
    IF w <> 6 THEN\n        RETURN 4\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn async_functions_return_their_results_to_each_await_and_replay_them() {
    let source = "FUNCTION DoubleInt(n AS INTEGER) AS INTEGER OR Error\n    RETURN n * 2\nEND FUNCTION\n\n\
FUNCTION Greet(name AS STRING) AS STRING OR Error\n    RETURN \"hi \" + name\nEND FUNCTION\n\n\
FUNCTION Start() AS VOID OR Error\n\
    LET t1 AS Task OR Error = ASYNC(DoubleInt, 21)\n\
    IF t1 IS Error THEN\n        RETURN t1\n    END IF\n\
    LET t2 AS Task OR Error = ASYNC(Greet, \"bn\")\n\
    IF t2 IS Error THEN\n        RETURN t2\n    END IF\n\
    LET second AS STRING OR Error = AWAIT(t2, 5000)\n\
    IF second IS Error THEN\n        RETURN second\n    END IF\n\
    PRINT second\n\
    LET first AS INTEGER OR Error = AWAIT(t1, 5000)\n\
    IF first IS Error THEN\n        RETURN first\n    END IF\n\
    PRINT first\n\
    LET again AS INTEGER OR Error = AWAIT(t1, 5000)\n\
    IF again IS Error THEN\n        RETURN again\n    END IF\n\
    PRINT again\n\
END FUNCTION\n";
    let outcome = execute(source, &[], "");
    assert_eq!(outcome.status, Ok(0), "{}", outcome.stdout);
    assert_eq!(outcome.stdout, "hi bn\n42\n42\n");
}

#[test]
fn object_fields_and_field_vectors_are_assigned_through_every_path() {
    assert_passes(
        "fields",
        "STRUCT Cell\n    Value AS INTEGER = 0\nEND STRUCT\n\n\
CLASS Grid\n    PUBLIC cells AS INTEGER[3] = [0, 0, 0]\n    PUBLIC marks AS Cell[2]\n    PUBLIC STATIC shared AS INTEGER[2] = [7, 8]\n    PUBLIC name AS STRING = \"grid\"\n\n\
    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n\n\
FUNCTION Start() AS INTEGER\n\
    LET grid AS Grid = NEW Grid()\n\
    grid.cells[1] = 5\n\
    grid.marks[0].Value = 3\n\
    grid.name = grid.name + \"!\"\n\
    Grid.shared[1] = 80\n\
    IF grid.cells[1] <> 5 OR grid.cells[0] <> 0 THEN\n        RETURN 1\n    END IF\n\
    IF grid.marks[0].Value <> 3 OR grid.marks[1].Value <> 0 THEN\n        RETURN 2\n    END IF\n\
    IF grid.name <> \"grid!\" THEN\n        RETURN 3\n    END IF\n\
    IF Grid.shared[0] <> 7 OR Grid.shared[1] <> 80 THEN\n        RETURN 4\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn input_reads_lines_until_end_of_input() {
    let source = "FUNCTION Start() AS INTEGER\n\
    LET count AS INTEGER = 0\n\
    LET line AS STRING OR EOF = INPUT()\n\
    WHILE NOT (line IS EOF)\n        PRINT line\n        count += 1\n        line = INPUT()\n    END WHILE\n\
    RETURN count\nEND FUNCTION\n";
    let outcome = execute(source, &[], "one\ntwo\nthree\n");
    assert_eq!(outcome.status, Ok(3));
    assert_eq!(outcome.stdout, "one\ntwo\nthree\n");
    assert_eq!(
        execute(source, &[], "").status,
        Ok(0),
        "empty input is EOF at once"
    );
}

#[test]
fn a_program_receives_its_arguments_and_reports_a_missing_index() {
    let source = "FUNCTION Start() AS INTEGER\n    PRINT LEN(HOST.Args), HOST.Args[1], HOST.Args[2]\n    RETURN LEN(HOST.Args)\nEND FUNCTION\n";
    let outcome = execute(source, &["prog", "alpha", "beta"], "");
    assert_eq!(outcome.status, Ok(3));
    assert_eq!(outcome.stdout, "3 alpha beta\n");
    assert_eq!(
        execute(source, &["prog"], "").status,
        Err("INDEX_OUT_OF_BOUNDS".to_string())
    );
}

#[test]
fn stop_ends_the_program_with_its_code_after_running_destructors() {
    let source = "CLASS Guard\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION DESTRUCTOR()\n        PRINT \"guard released\"\n    END FUNCTION\nEND CLASS\n\n\
FUNCTION Start() AS VOID\n    LET guard AS Guard = NEW Guard()\n    STOP 4\nEND FUNCTION\n";
    let outcome = execute(source, &[], "");
    assert_eq!(outcome.status, Ok(4));
    assert_eq!(outcome.stdout, "guard released\n");
}

#[test]
fn narrowing_and_casts_keep_values_in_range_and_trap_outside_it() {
    assert_passes(
        "casts",
        "FUNCTION Start() AS INTEGER\n\
    LET wide AS INT64 = 200\n\
    LET octet AS BYTE = wide AS BYTE\n\
    IF octet <> 200 THEN\n        RETURN 1\n    END IF\n\
    LET real AS FLOAT = 7 AS FLOAT\n\
    IF real <> 7.0 THEN\n        RETURN 2\n    END IF\n\
    LET truncated AS INTEGER = 3.9 AS INTEGER\n\
    IF truncated <> 3 THEN\n        RETURN 3\n    END IF\n\
    LET single AS FLOAT32 = 0.5\n\
    LET doubled AS FLOAT = single AS FLOAT\n\
    IF doubled <> 0.5 THEN\n        RETURN 4\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
    let narrow = "FUNCTION Start() AS INTEGER\n    LET wide AS INT64 = 300\n    LET octet AS BYTE = wide AS BYTE\n    RETURN 0\nEND FUNCTION\n";
    assert!(execute(narrow, &[], "").status.is_err());
}

#[test]
fn unary_boolean_and_float_operators_follow_their_definitions() {
    assert_passes(
        "operators",
        "FUNCTION Start() AS INTEGER\n\
    LET five AS INTEGER = 5\n\
    IF -five <> -5 OR -(-five) <> 5 THEN\n        RETURN 1\n    END IF\n\
    IF NOT five <> -6 THEN\n        RETURN 2\n    END IF\n\
    LET yes AS BOOLEAN = TRUE\n    LET no AS BOOLEAN = FALSE\n\
    IF (yes AND no) OR NOT (yes OR no) OR NOT (yes XOR no) OR (yes XOR yes) THEN\n        RETURN 3\n    END IF\n\
    LET x AS FLOAT = 7.5\n\
    IF x + 0.5 <> 8.0 OR x - 0.5 <> 7.0 OR x * 2.0 <> 15.0 OR x / 2.5 <> 3.0 THEN\n        RETURN 4\n    END IF\n\
    IF -x <> -7.5 THEN\n        RETURN 6\n    END IF\n\
    IF 2.0 ** 0.5 < 1.41 OR 2.0 ** 0.5 > 1.42 THEN\n        RETURN 7\n    END IF\n\
    LET big AS FLOAT = 1.0 / 0.0\n\
    IF NOT (big IS INF) THEN\n        RETURN 8\n    END IF\n\
    IF NOT ((0.0 / 0.0) IS NAN) THEN\n        RETURN 9\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

#[test]
fn every_integer_width_adds_subtracts_and_multiplies_within_its_range() {
    assert_passes(
        "widths",
        "FUNCTION Start() AS INTEGER\n\
    LET a AS INT8 = 100\n    LET b AS INT8 = 27\n    IF a + b <> 127 OR a - b <> 73 THEN\n        RETURN 1\n    END IF\n\
    LET c AS BYTE = 200\n    LET d AS BYTE = 55\n    IF c + d <> 255 OR c - d <> 145 THEN\n        RETURN 2\n    END IF\n\
    LET e AS INT16 = 30000\n    IF e + 2767 <> 32767 THEN\n        RETURN 3\n    END IF\n\
    LET f AS UINT16 = 65000\n    IF f + 535 <> 65535 THEN\n        RETURN 4\n    END IF\n\
    LET g AS UINT32 = 4000000000\n    IF g + 294967295 <> 4294967295 THEN\n        RETURN 5\n    END IF\n\
    LET h AS INT64 = 9223372036854775807\n    IF h - 1 <> 9223372036854775806 THEN\n        RETURN 6\n    END IF\n\
    LET i AS UINT64 = 18446744073709551614\n    IF i + 1 <> 18446744073709551615 THEN\n        RETURN 7\n    END IF\n\
    IF 7 DIV 2 <> 3 OR -7 DIV 2 <> -4 OR 7 DIV -2 <> -3 OR 7 % -3 <> 1 OR -7 % 2 <> 1 THEN\n        RETURN 8\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
    for (declaration, expression) in [
        ("LET a AS INT8 = 127", "a + 1"),
        ("LET a AS BYTE = 0", "a - 1"),
        ("LET a AS INT16 = -32768", "a - 1"),
        ("LET a AS UINT32 = 4294967295", "a + 1"),
        ("LET a AS INT64 = 9223372036854775807", "a * 2"),
    ] {
        let source = format!(
            "FUNCTION Start() AS INTEGER\n    {declaration}\n    LET b AS INTEGER = ({expression}) AS INTEGER\n    RETURN 0\nEND FUNCTION\n"
        );
        assert_eq!(
            execute(&source, &[], "").status,
            Err("NUMERIC_OVERFLOW".to_string()),
            "{declaration}; {expression}"
        );
    }
}

#[test]
fn strings_compare_and_concatenate_by_scalar_value() {
    assert_passes(
        "string operators",
        "FUNCTION Start() AS INTEGER\n\
    LET a AS STRING = \"ab\"\n    LET b AS STRING = \"b\"\n\
    IF NOT (a < b AND a <= b AND b > a AND b >= a AND a <> b AND a = \"ab\") THEN\n        RETURN 1\n    END IF\n\
    IF a + b + \"!\" <> \"abb!\" THEN\n        RETURN 2\n    END IF\n\
    LET empty AS STRING = \"\"\n    IF LEN(empty) <> 0 OR empty + a <> a THEN\n        RETURN 3\n    END IF\n\
    LET accent AS STRING = \"caf\u{e9}\"\n    IF LEN(accent) <> 4 THEN\n        RETURN 4\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
    let out_of_range = "FUNCTION Start() AS INTEGER\n    LET s AS STRING = \"ab\"\n    LET i AS INTEGER = 2\n    PRINT s[i]\n    RETURN 0\nEND FUNCTION\n";
    assert_eq!(
        execute(out_of_range, &[], "").status,
        Err("INDEX_OUT_OF_BOUNDS".to_string())
    );
}

#[test]
fn compound_assignment_applies_each_operator_to_variables_fields_and_elements() {
    assert_passes(
        "compound assignment",
        "STRUCT Box\n    Count AS INTEGER = 1\nEND STRUCT\n\n\
FUNCTION Start() AS INTEGER\n\
    LET n AS INTEGER = 10\n    n += 5\n    n -= 3\n    n *= 2\n    n %= 7\n    IF n <> 3 THEN\n        RETURN 1\n    END IF\n\
    LET values AS INTEGER[3] = [1, 2, 3]\n    values[1] += 10\n    values[2] *= 4\n    IF values[1] <> 12 OR values[2] <> 12 THEN\n        RETURN 2\n    END IF\n\
    LET box AS Box\n    box.Count += 41\n    IF box.Count <> 42 THEN\n        RETURN 3\n    END IF\n\
    LET x AS FLOAT = 2.0\n    x **= 3.0\n    x /= 4.0\n    IF x <> 2.0 THEN\n        RETURN 4\n    END IF\n\
    n++\n    n--\n    n++\n    IF n <> 4 THEN\n        RETURN 5\n    END IF\n\
    RETURN 0\nEND FUNCTION\n",
    );
}

const HOLDER: &str = "CLASS Item\n    PUBLIC id AS INTEGER = 0\n    PUBLIC FUNCTION CONSTRUCTOR(id AS INTEGER)\n        SELF.id = id\n    END FUNCTION\n    PUBLIC FUNCTION DESTRUCTOR()\n        PRINT \"free\", SELF.id\n    END FUNCTION\nEND CLASS\n\n\
CLASS Holder\n    PUBLIC item AS Item OR NULL = NULL\n    PUBLIC slots AS Item[2] = [NEW Item(8), NEW Item(9)]\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS\n\n\
FUNCTION Start() AS VOID\n\
    LET h AS Holder = NEW Holder()\n\
    h.item = NEW Item(1)\n\
    h.item = NEW Item(2)\n\
    PRINT \"replaced\"\n\
    h.slots[0] = NEW Item(3)\n\
    h.slots[0] = NEW Item(4)\n\
    PRINT \"slots\"\n\
    LET items AS Item[2] = [NEW Item(5), NEW Item(6)]\n\
    items[0] = NEW Item(7)\n\
    PRINT \"end\"\n\
END FUNCTION\n";

#[test]
fn replacing_an_object_in_a_field_or_a_vector_slot_releases_the_previous_one_at_once() {
    let outcome = execute(HOLDER, &[], "");
    assert_eq!(outcome.status, Ok(0), "{}", outcome.stdout);
    let lines: Vec<&str> = outcome.stdout.lines().collect();
    let position = |line: &str| {
        lines
            .iter()
            .position(|actual| *actual == line)
            .unwrap_or_else(|| panic!("{line:?} missing from {lines:?}"))
    };
    assert!(
        position("free 1") < position("replaced"),
        "the first item goes when replaced"
    );
    assert!(position("free 8") < position("free 3") && position("free 3") < position("slots"));
    assert!(
        position("free 5") < position("end"),
        "the replaced vector element goes at once"
    );
    let at_exit = &lines[position("end") + 1..];
    let mut released: Vec<&str> = at_exit.to_vec();
    released.sort_unstable();
    assert_eq!(released, ["free 2", "free 4", "free 6", "free 7", "free 9"]);
}

#[test]
fn releasing_a_binding_twice_is_a_double_release() {
    let source = "FUNCTION Start() AS VOID\n    LET cells AS POINTER TO INTEGER[] = NEW INTEGER[2]\n    RELEASE cells\n    RELEASE cells\nEND FUNCTION\n";
    assert_eq!(
        execute(source, &[], "").status,
        Err("DOUBLE_RELEASE".to_string())
    );
}

#[test]
fn a_dynamic_vector_dimension_must_be_a_non_negative_size() {
    let sized = "FUNCTION Start() AS INTEGER\n    LET n AS INTEGER = 3\n    LET dynamic AS INTEGER[n]\n    RETURN LEN(dynamic)\nEND FUNCTION\n";
    assert_eq!(execute(sized, &[], "").status, Ok(3));
    let negative = "FUNCTION Start() AS INTEGER\n    LET n AS INTEGER = -1\n    LET dynamic AS INTEGER[n]\n    RETURN LEN(dynamic)\nEND FUNCTION\n";
    assert_eq!(
        execute(negative, &[], "").status,
        Err("INVALID_VECTOR_DIMENSION".to_string())
    );
}

#[path = "program_host_tests.rs"]
mod host;
