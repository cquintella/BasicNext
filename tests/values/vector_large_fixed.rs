// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Large fixed vectors and the stack of a program (0.7.md, "Program stack"):
//! literal dimensions are on the stack, which `program.stack_bytes` sizes; a
//! frame that does not fit is `STACK_OVERFLOW`, in every place a function is
//! entered from, and never reaches the stack of another task.

use super::support;

use std::{fs, path::Path, process::Command, time::Duration};
use support::{ProcessOutput, TestDir, bnc, bni, run};

const TIME_LIMIT: Duration = Duration::from_secs(120);
/// The smallest stack the configuration accepts.
const SMALL: &str = "[program]\nstack_bytes = 1048576\n";
/// More elements than fit in the smallest stack (4 MB of `INTEGER`).
const TOO_LARGE: &str = "1000000";
const CONFIG_INVALID_STATUS: i32 = 2;

struct Program {
    directory: TestDir,
}

impl Program {
    fn new(label: &str, text: &str) -> Self {
        let directory = TestDir::new(label).expect("a directory");
        fs::write(directory.join("main.bn"), text).expect("the program");
        Self { directory }
    }

    fn output(&self, mut command: Command, config: Option<&Path>) -> ProcessOutput {
        command.current_dir(self.directory.path());
        match config {
            Some(path) => command.env("BN_HOST_CONFIG", path),
            None => command.env_remove("BN_HOST_CONFIG"),
        };
        run(&mut command, None, TIME_LIMIT).expect("run")
    }

    /// The program built by `bnc`: at both ends of `--opt`, and with dynamic
    /// libraries.
    fn compiled(&self) -> Vec<(String, Command)> {
        let builds: [&[&str]; 3] = [&[], &["--opt", "none"], &["--dynamic-libraries"]];
        (builds.iter().enumerate())
            .map(|(index, options)| {
                let name = format!("main{index}{}", std::env::consts::EXE_SUFFIX);
                let artifact = self.directory.join(name);
                let mut build = bnc();
                build.args(*options).arg("main.bn").arg("-o").arg(&artifact);
                let output = self.output(build, None);
                let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                assert!(output.status.success(), "bnc {options:?}: {stderr}");
                (format!("bnc {options:?}"), Command::new(artifact))
            })
            .collect()
    }

    fn interpreted() -> (String, Command) {
        let mut command = bni();
        command.args(["run", "main.bn"]);
        ("bni".into(), command)
    }

    /// The outputs of `modes` under the configuration text `config`.
    fn outputs(
        &self,
        modes: Vec<(String, Command)>,
        config: Option<&str>,
    ) -> Vec<(String, ProcessOutput)> {
        let path = config.map(|text| {
            let path = self.directory.join("stack.toml");
            fs::write(&path, text).expect("the configuration");
            path
        });
        (modes.into_iter())
            .map(|(how, command)| (how, self.output(command, path.as_deref())))
            .collect()
    }

    fn every_mode(&self) -> Vec<(String, Command)> {
        let mut modes = vec![Self::interpreted()];
        modes.extend(self.compiled());
        modes
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn text_of(output: &ProcessOutput) -> String {
    text(&output.stderr)
}

fn assert_prints(outputs: Vec<(String, ProcessOutput)>, expected: &str) {
    for (how, output) in outputs {
        let stderr = text(&output.stderr);
        assert!(
            output.status.success(),
            "{how}: {:?} {stderr}",
            output.status
        );
        assert_eq!(text(&output.stdout), expected, "{how}");
    }
}

/// Each output prints `before`, then stops because of a call to `callee`.
fn assert_overflows(outputs: Vec<(String, ProcessOutput)>, before: &str, callee: &str) {
    for (how, mut output) in outputs {
        output.accept_expected_status();
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{how}: {stderr}");
        assert!(
            stderr.contains(&format!(
                "error[STACK_OVERFLOW]: Stack overflow: Calling {callee} would exhaust the call stack."
            )),
            "{how}: {stderr}"
        );
        assert_eq!(text(&output.stdout), before, "{how}");
    }
}

const LARGE: &str = "FUNCTION Fill() AS INTEGER[1000000]
    LET made AS INTEGER[1000000]
    made[999999] = 7
    RETURN made
END FUNCTION

FUNCTION Large() AS VOID
    LET v AS INTEGER[3000000]
    FOR i AS INTEGER = 0 TO 2999999
        v[i] = i
    END FOR
    PRINT v[0], v[2999999]
END FUNCTION

FUNCTION Rows() AS VOID
    LET pair AS INTEGER[2][500000]
    pair[0][499999] = 1
    pair[1][499999] = 2
    LET first AS INTEGER[500000] = pair[0]
    pair[0] = pair[1]
    pair[1] = first
    PRINT pair[0][499999], pair[1][499999]
END FUNCTION

FUNCTION Texts() AS VOID
    LET t AS STRING[200000]
    t[199999] = \"last\"
    PRINT LEN(t[0]), t[199999]
END FUNCTION

FUNCTION Start() AS VOID
    Large()
    LET sum AS INTEGER = 0
    FOR EACH item AS INTEGER IN Fill()
        sum = sum + item
    END FOR
    PRINT sum
    Rows()
    Texts()
END FUNCTION
";

#[test]
fn a_large_fixed_vector_runs_on_the_stack_of_the_program() {
    let program = Program::new("large-fixed", LARGE);
    let outputs = program.outputs(program.every_mode(), None);
    assert_prints(outputs, "0 2999999\n7\n2 1\n0 last\n");
}

#[test]
fn a_large_fixed_vector_runs_in_a_task() {
    let program = Program::new(
        "large-fixed-task",
        "FUNCTION Work(n AS INTEGER) AS INTEGER OR Error
    LET v AS INTEGER[3000000]
    v[2999999] = n
    RETURN v[2999999]
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET task AS Task OR Error = ASYNC(Work, 5)
    IF task IS Error THEN
        RETURN task
    END IF
    LET made AS INTEGER OR Error = AWAIT(task, 60000)
    IF made IS Error THEN
        RETURN made
    END IF
    PRINT made
END FUNCTION
",
    );
    assert_prints(program.outputs(program.every_mode(), None), "5\n");
}

/// One function that asks for more stack than there is, by where it is entered.
fn entries() -> Vec<(&'static str, String, &'static str, &'static str)> {
    let vector = format!("    LET v AS INTEGER[{TOO_LARGE}]\n    v[0] = 1\n    PRINT v[0]\n");
    let start = "FUNCTION Start() AS VOID\n    PRINT \"in\"\n";
    let end = "    PRINT \"out\"\nEND FUNCTION\n";
    vec![
        (
            "direct",
            format!("FUNCTION Big() AS VOID\n{vector}END FUNCTION\n{start}    Big()\n{end}"),
            "in\n",
            "Big",
        ),
        (
            "branch",
            format!(
                "FUNCTION Big(k AS INTEGER) AS VOID
    IF k = 1 THEN
        LET v AS INTEGER[{TOO_LARGE}]
        v[k] = k
        PRINT v[k]
    END IF
END FUNCTION
{start}    Big(0)\n{end}"
            ),
            "in\n",
            "Big",
        ),
        (
            "start",
            format!("FUNCTION Start() AS VOID\n{vector}END FUNCTION\n"),
            "",
            "Start",
        ),
        (
            "two dimensions",
            format!(
                "FUNCTION Big() AS VOID\n    LET v AS INTEGER[2][{TOO_LARGE}]\n    PRINT v[1][0]\nEND FUNCTION\n{start}    Big()\n{end}"
            ),
            "in\n",
            "Big",
        ),
        (
            "destructor",
            format!(
                "CLASS Box\n    PUBLIC n AS INTEGER = 1\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION DESTRUCTOR()\n{vector}    END FUNCTION\nEND CLASS\n{start}    LET b AS Box = NEW Box()\n    RELEASE b\n{end}"
            ),
            "in\n",
            "Box.DESTRUCTOR",
        ),
        (
            "class initialiser",
            format!(
                "CLASS Keep\n    PUBLIC STATIC v AS INTEGER[{TOO_LARGE}]\nEND CLASS\n{start}    PRINT Keep.v[5]\n{end}"
            ),
            "in\n",
            "Keep.$init",
        ),
        (
            "structure default",
            format!(
                "STRUCT Wide\n    PUBLIC v AS INTEGER[{TOO_LARGE}]\nEND STRUCT\n{start}    LET w AS Wide\n    PRINT w.v[3]\n{end}"
            ),
            "in\n",
            "Wide.$default",
        ),
        (
            "override",
            format!(
                "CLASS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Go() AS VOID\n        PRINT \"base\"\n    END FUNCTION\nEND CLASS
CLASS Big EXTENDS Base\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC OVERRIDE FUNCTION Go() AS VOID\n{vector}    END FUNCTION\nEND CLASS\n{start}    LET b AS Base = NEW Big()\n    b.Go()\n{end}"
            ),
            "in\n",
            "Base.Go",
        ),
        (
            "function value",
            format!(
                "FUNCTION Big(k AS INTEGER) AS VOID\n{vector}END FUNCTION\n{start}    LET f AS FUNCTION(INTEGER) AS VOID = Big\n    f(1)\n{end}"
            ),
            "in\n",
            "Big",
        ),
        (
            "interface",
            format!(
                "INTERFACE Goes\n    FUNCTION Go() AS VOID\nEND INTERFACE
CLASS Big IMPLEMENTS Goes\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Go() AS VOID\n{vector}    END FUNCTION\nEND CLASS\n{start}    LET g AS Goes = NEW Big()\n    g.Go()\n{end}"
            ),
            "in\n",
            "Goes.Go",
        ),
    ]
}

/// `bni` keeps the elements on the heap, so only `bnc` stops here.
#[test]
fn a_frame_that_does_not_fit_stops_wherever_it_is_entered_from() {
    for (label, source, before, callee) in entries() {
        let program = Program::new("large-entry", &source);
        eprintln!("== {label}");
        assert_overflows(
            program.outputs(program.compiled(), Some(SMALL)),
            before,
            callee,
        );
    }
}

/// The vectors of the caller count too: each frame fits alone, not both.
#[test]
fn a_frame_that_does_not_fit_below_its_caller_stops() {
    let inner = "FUNCTION Inner(k AS INTEGER) AS INTEGER
    LET w AS INTEGER[COUNT]
    FOR i AS INTEGER = 0 TO LEN(w) - 1
        w[i] = k
    END FOR
    RETURN w[0] + w[LEN(w) - 1]
END FUNCTION

FUNCTION Outer(k AS INTEGER) AS INTEGER
    LET v AS INTEGER[COUNT]
    FOR i AS INTEGER = 0 TO LEN(v) - 1
        v[i] = k
    END FOR
    PRINT \"outer\"
    RETURN CALL(k) + v[0] + v[LEN(v) - 1]
END FUNCTION

FUNCTION Start() AS VOID
    PRINT Outer(1)
END FUNCTION
";
    let value = "    LET f AS FUNCTION(INTEGER) AS INTEGER = Inner\n    PRINT \"outer\"\n";
    let named = inner.replace("CALL", "Inner");
    let through_a_value = inner
        .replace("    PRINT \"outer\"\n", value)
        .replace("CALL", "f");
    for text in [named, through_a_value] {
        let large = Program::new("large-pair", &text.replace("COUNT", "15000000"));
        assert_overflows(large.outputs(large.compiled(), None), "outer\n", "Inner");
        let fits = Program::new("small-pair", &text.replace("COUNT", "7000000"));
        assert_prints(fits.outputs(fits.compiled(), None), "outer\n4\n");
    }
}

/// A call through a `FUNCTION` value checks the stack as one by name does.
#[test]
fn a_call_through_a_function_value_stops_in_every_mode() {
    let text = "FUNCTION Again(n AS INTEGER) AS INTEGER
    LET f AS FUNCTION(INTEGER) AS INTEGER = Again
    IF n = 0 THEN
        RETURN 0
    END IF
    RETURN f(n - 1) + 1
END FUNCTION

FUNCTION Work(n AS INTEGER) AS INTEGER OR Error
    LET f AS FUNCTION(INTEGER) AS INTEGER = Again
    RETURN f(n)
END FUNCTION

FUNCTION Try(n AS INTEGER) AS VOID
    LET task AS Task OR Error = ASYNC(Work, n)
    IF task IS Error THEN
        RETURN
    END IF
    LET made AS INTEGER OR Error = AWAIT(task, 60000)
    PRINT made IS Error
END FUNCTION

FUNCTION Start() AS VOID
    Try(100)
    Try(1000000000)
    PRINT Again(100)
    PRINT Again(1000000000)
END FUNCTION
";
    let program = Program::new("function-value-recursion", text);
    let outputs = program.outputs(program.every_mode(), Some(SMALL));
    for (how, output) in &outputs {
        let stderr = text_of(output);
        assert_eq!(
            stderr.matches("Calling Again would exhaust").count(),
            2,
            "{how}: {stderr}"
        );
    }
    assert_overflows(outputs, "FALSE\nTRUE\n100\n", "Again");
}

#[test]
fn a_recursion_with_a_vector_in_its_frame_stops_in_every_mode() {
    let program = |elements: &str| {
        let text = "FUNCTION Down(n AS INTEGER) AS INTEGER
    LET v AS INTEGER[COUNT]
    v[n % COUNT] = n
    RETURN Down(n + 1) + v[n % COUNT]
END FUNCTION
FUNCTION Start() AS VOID
    PRINT \"in\"
    PRINT Down(0)
END FUNCTION
";
        Program::new("large-recursion", &text.replace("COUNT", elements))
    };
    let stops = |outputs| assert_overflows(outputs, "in\n", "Down");
    let large = program("20000");
    stops(large.outputs(large.compiled(), None));
    stops(large.outputs(large.every_mode(), Some(SMALL)));
    // `bni` keeps each vector on the heap: at the depth of the default stack
    // the large ones would take gigabytes.
    let small = program("200");
    stops(small.outputs(small.every_mode(), None));
}

/// Some systems take the storage of the `STATIC` fields from the stack of a
/// thread: the program still has all of its own.
#[test]
fn a_large_static_takes_nothing_from_the_stack() {
    let program = Program::new(
        "large-static",
        "CLASS Keep
    PUBLIC STATIC v AS INTEGER[10000000]
END CLASS

FUNCTION Large(n AS INTEGER) AS INTEGER
    LET v AS INTEGER[10000000]
    v[9999999] = n
    RETURN v[9999999]
END FUNCTION

FUNCTION Work(n AS INTEGER) AS INTEGER OR Error
    RETURN Large(n)
END FUNCTION

FUNCTION Start() AS VOID OR Error
    Keep.v[9999999] = 3
    PRINT Keep.v[9999999], Large(4)
    LET task AS Task OR Error = ASYNC(Work, 5)
    IF task IS Error THEN
        RETURN task
    END IF
    LET made AS INTEGER OR Error = AWAIT(task, 60000)
    IF made IS Error THEN
        RETURN made
    END IF
    PRINT made
END FUNCTION
",
    );
    let outputs = program.outputs(program.compiled(), None);
    assert_prints(outputs, "3 4\n5\n");
}

#[test]
fn a_recursion_in_a_task_stops_that_task_in_every_mode() {
    let program = Program::new(
        "large-task-recursion",
        "FUNCTION Down(n AS INTEGER) AS INTEGER
    LET v AS INTEGER[2000]
    v[n % 2000] = n
    IF n = 0 THEN
        RETURN 0
    END IF
    RETURN Down(n - 1) + v[n % 2000] - n
END FUNCTION

FUNCTION Work(n AS INTEGER) AS INTEGER OR Error
    RETURN Down(n)
END FUNCTION

FUNCTION Try(n AS INTEGER) AS VOID
    LET task AS Task OR Error = ASYNC(Work, n)
    IF task IS Error THEN
        RETURN
    END IF
    LET made AS INTEGER OR Error = AWAIT(task, 60000)
    PRINT made IS Error
END FUNCTION

FUNCTION Start() AS VOID
    Try(500)
    Try(100000000)
END FUNCTION
",
    );
    for (how, output) in program.outputs(program.every_mode(), None) {
        let stderr = text(&output.stderr);
        assert!(output.status.success(), "{how}: {stderr}");
        assert_eq!(text(&output.stdout), "FALSE\nTRUE\n", "{how}: {stderr}");
        assert!(
            stderr.contains("Calling Down would exhaust"),
            "{how}: {stderr}"
        );
    }
}

/// A frame too large for a task ends that task alone, and the vectors of the
/// other tasks keep their elements.
#[test]
fn a_frame_too_large_for_a_task_never_reaches_another_task() {
    let program = Program::new(
        "large-neighbour",
        "FUNCTION Victim(rounds AS INTEGER) AS INTEGER OR Error
    LET v AS INTEGER[100000]
    FOR i AS INTEGER = 0 TO 99999
        v[i] = 1
    END FOR
    LET changed AS INTEGER = 0
    FOR r AS INTEGER = 1 TO rounds
        FOR i AS INTEGER = 0 TO 99999
            IF v[i] <> 1 THEN
                changed = changed + 1
            END IF
        END FOR
    END FOR
    RETURN changed
END FUNCTION

FUNCTION Clash(k AS INTEGER) AS INTEGER OR Error
    IF k = 1 THEN
        LET huge AS INTEGER[600000]
        huge[k] = k
        RETURN huge[k]
    END IF
    LET small AS INTEGER[1000]
    FOR i AS INTEGER = 0 TO 999
        small[i] = i
    END FOR
    RETURN small[999]
END FUNCTION

FUNCTION Changed(task AS Task OR Error) AS INTEGER
    IF task IS Error THEN
        RETURN -1
    END IF
    LET changed AS INTEGER OR Error = AWAIT(task, 60000)
    IF changed IS Error THEN
        RETURN -2
    END IF
    RETURN changed
END FUNCTION

FUNCTION Start() AS VOID OR Error
    LET first AS Task OR Error = ASYNC(Victim, 10)
    LET second AS Task OR Error = ASYNC(Victim, 10)
    LET big AS Task OR Error = ASYNC(Clash, 0)
    IF big IS Error THEN
        RETURN big
    END IF
    LET ended AS INTEGER OR Error = AWAIT(big, 60000)
    PRINT ended IS Error
    PRINT Changed(first)
    PRINT Changed(second)
END FUNCTION
",
    );
    for (how, output) in program.outputs(program.compiled(), Some(SMALL)) {
        let stderr = text(&output.stderr);
        assert!(output.status.success(), "{how}: {stderr}");
        assert_eq!(text(&output.stdout), "TRUE\n0\n0\n", "{how}: {stderr}");
        assert!(
            stderr.contains("Calling Clash would exhaust"),
            "{how}: {stderr}"
        );
    }
}

#[test]
fn the_configuration_sizes_the_stack_of_start_and_of_tasks() {
    let program = Program::new(
        "large-config",
        "FUNCTION Large() AS VOID
    LET v AS INTEGER[25000000]
    v[24999999] = 3
    PRINT v[24999999]
END FUNCTION

FUNCTION Start() AS VOID
    Large()
END FUNCTION
",
    );
    let larger = "[program]\nstack_bytes = 268435456\n";
    assert_overflows(program.outputs(program.compiled(), None), "", "Large");
    assert_prints(program.outputs(program.every_mode(), Some(larger)), "3\n");
    for (how, mut output) in
        program.outputs(program.every_mode(), Some("[program]\nstack_bytes = 1\n"))
    {
        output.accept_expected_status();
        let stderr = text(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(CONFIG_INVALID_STATUS),
            "{how}: {stderr}"
        );
        assert!(stderr.contains("error[CONFIG_INVALID]"), "{how}: {stderr}");
        assert!(stderr.contains("program.stack_bytes"), "{how}: {stderr}");
        assert_eq!(text(&output.stdout), "", "{how}");
    }
}

/// The line that the diagnostic of a call that exhausts the stack names is the
/// same in every mode, whoever makes the call: a `FUNCTION` value, or the
/// statement that releases the last reference to an object.
#[test]
fn vector_large_fixed_stack_overflow_names_the_line_of_the_call() {
    const LIST: &str = "CLASS Node
    PUBLIC next AS Node OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR(next AS Node OR NULL)
        SELF.next = next
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        LET n AS Node OR NULL = SELF.next
        SELF.next = NULL
        RELEASING
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET head AS Node OR NULL = NULL
    FOR i AS INTEGER = 1 TO 60000
        head = NEW Node(head)
    END FOR
    PRINT \"in\"
    head = NULL
END FUNCTION
";
    let value = "FUNCTION Again(n AS INTEGER) AS INTEGER
    LET f AS FUNCTION(INTEGER) AS INTEGER = Again
    RETURN f(n + 1)
END FUNCTION

FUNCTION Start() AS VOID
    PRINT \"in\"
    PRINT Again(1)
END FUNCTION
";
    for (label, source, callee, place) in [
        ("value", value.to_owned(), "Again", "main.bn:3:12"),
        (
            "released",
            LIST.replace(
                "RELEASING",
                "IF n IS Node THEN\n            RELEASE n\n        END IF",
            ),
            "Node.DESTRUCTOR",
            "main.bn:10:13",
        ),
        (
            "replaced",
            LIST.replace("RELEASING", "n = NULL"),
            "Node.DESTRUCTOR",
            "main.bn:9:9",
        ),
        (
            "end of the scope",
            LIST.replace(
                "RELEASING",
                "IF n IS NULL THEN\n            PRINT \"last\"\n        END IF",
            ),
            "Node.DESTRUCTOR",
            "main.bn:7:9",
        ),
    ] {
        let program = Program::new("overflow-line", &source);
        let outputs = program.outputs(program.every_mode(), Some(SMALL));
        let reports: Vec<String> = outputs.iter().map(|(_, output)| text_of(output)).collect();
        assert_overflows(outputs, "in\n", callee);
        for report in &reports {
            assert!(report.contains(place), "{label}: {report}");
            assert_eq!(report, &reports[0], "{label}");
        }
    }
}

/// A `DESTRUCTOR` that runs for what another object held is reported at the
/// statement that started the destruction. `bni` may stop one call earlier, so
/// only the place is the same in every mode.
#[test]
fn vector_large_fixed_stack_overflow_of_a_held_object_names_the_release() {
    let source = "CLASS Holder
    PUBLIC node AS Node OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR(node AS Node OR NULL)
        SELF.node = node
    END FUNCTION
END CLASS

CLASS Node
    PUBLIC held AS Holder OR NULL = NULL
    PUBLIC FUNCTION CONSTRUCTOR(held AS Holder OR NULL)
        SELF.held = held
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR()
        SELF.held = NULL
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET head AS Holder OR NULL = NULL
    FOR i AS INTEGER = 1 TO 60000
        head = NEW Holder(NEW Node(head))
    END FOR
    PRINT \"in\"
    head = NULL
END FUNCTION
";
    let program = Program::new("overflow-held", source);
    for (mode, output) in program.outputs(program.every_mode(), Some(SMALL)) {
        let report = text_of(&output);
        assert!(report.contains("STACK_OVERFLOW"), "{mode}: {report}");
        assert!(report.contains("main.bn:14:9"), "{mode}: {report}");
    }
}
