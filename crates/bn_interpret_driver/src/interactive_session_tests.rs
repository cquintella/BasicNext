// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Interactive sessions (ide-tooling.md, "Interactive sessions"): carried
//! bindings of every type, redefinition across turns, expression diagnostics.

use super::{InteractiveCoordinator, TurnOutcome};
use bn_frontend::SessionAccumulator;
use bn_interp::{HostEnv, session::InteractiveSession};

struct Session {
    accumulator: SessionAccumulator,
    session: InteractiveSession,
}

impl Session {
    fn new() -> Self {
        Self {
            accumulator: SessionAccumulator::new(),
            session: InteractiveSession::new(HostEnv::sandbox(Vec::new())),
        }
    }

    /// A session whose host has the default providers (`HOST.Net` included).
    fn with_providers() -> Self {
        use crate::environment::HostEnvDefaults as _;
        Self {
            accumulator: SessionAccumulator::new(),
            session: InteractiveSession::new(HostEnv::sandbox(Vec::new()).with_default_providers()),
        }
    }

    fn turn(&mut self, source: &str) -> TurnOutcome {
        InteractiveCoordinator::execute_turn(&mut self.accumulator, &mut self.session, source)
    }

    /// Runs `source` and returns what it printed; panics on any failure.
    fn ok(&mut self, source: &str) -> String {
        match self.turn(source) {
            TurnOutcome::Success(result) => result.stdout,
            other => panic!("turn {source:?} failed: {other:?}"),
        }
    }

    fn code(&mut self, source: &str) -> String {
        match self.turn(source) {
            TurnOutcome::CompilationFailure(diagnostic) => diagnostic.code.to_string(),
            other => panic!("turn {source:?} must not compile: {other:?}"),
        }
    }
}

#[test]
fn an_alternative_binding_carries_to_later_turns() {
    let mut s = Session::new();
    s.ok("LET r AS INTEGER OR Error = 5");
    s.ok("PRINT 1");
    assert_eq!(s.ok("IF r IS INTEGER THEN\n    PRINT r + 1\nEND IF"), "6\n");
}

/// The type of a `CLASS` binding carries: the next turn compiles. That the
/// object survives the turn that made it is tested with the ARC cases below.
#[test]
fn a_class_binding_carries_to_later_turns() {
    let mut s = Session::new();
    s.ok("CLASS Box\n    PUBLIC label AS STRING = \"b\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS");
    s.ok("LET b AS Box = NEW Box()");
    assert_eq!(s.ok("PRINT 1"), "1\n");
}

#[test]
fn a_function_value_binding_carries_to_later_turns() {
    let mut s = Session::new();
    s.ok("FUNCTION Twice(n AS INTEGER) AS INTEGER\n    RETURN n * 2\nEND FUNCTION");
    s.ok("LET f AS FUNCTION(INTEGER) AS INTEGER = Twice");
    assert_eq!(s.ok("PRINT f(4)"), "8\n");
}

#[test]
fn a_variable_can_be_redefined_by_a_later_turn() {
    let mut s = Session::new();
    s.ok("LET x AS INTEGER = 1");
    s.ok("LET x AS STRING = \"one\"");
    assert_eq!(s.ok("PRINT x"), "one\n");
}

#[test]
fn a_function_can_be_redefined_by_a_later_turn() {
    let mut s = Session::new();
    s.ok("FUNCTION F() AS INTEGER\n    RETURN 1\nEND FUNCTION");
    s.ok("FUNCTION F() AS INTEGER\n    RETURN 2\nEND FUNCTION");
    assert_eq!(s.ok("PRINT F()"), "2\n");
}

#[test]
fn a_repeated_name_within_one_turn_is_still_duplicate() {
    let mut s = Session::new();
    assert_eq!(
        s.code("LET y AS INTEGER = 1\nLET y AS INTEGER = 2"),
        "DUPLICATE_NAME"
    );
}

#[test]
fn an_unknown_name_in_an_expression_is_name_not_found() {
    let mut s = Session::new();
    assert_eq!(s.code("unknown_var"), "NAME_NOT_FOUND");
}

#[test]
fn a_mistyped_expression_is_type_mismatch() {
    let mut s = Session::new();
    assert_eq!(s.code("1 + \"a\""), "TYPE_MISMATCH");
}

#[test]
fn an_imported_type_binding_carries_to_later_turns() {
    let mut s = Session::with_providers();
    s.ok("IMPORT HOST.Net AS Net");
    s.ok("LET a AS Net.Address OR Error = Net.Address.Parse(\"127.0.0.1\")");
    assert_eq!(s.ok("PRINT 1"), "1\n");
}

#[test]
fn an_interface_with_methods_is_one_turn() {
    let mut s = Session::new();
    s.ok("INTERFACE Greeter\n    FUNCTION Greet() AS STRING\nEND INTERFACE");
    assert_eq!(s.ok("PRINT 1"), "1\n");
}

const BOX_V1: &str = "CLASS Box\n    PUBLIC label AS STRING = \"b\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS";
const BOX_V2: &str = "CLASS Box\n    PUBLIC size AS INTEGER = 1\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS";

/// A `CLASS` is not defined again while a carried variable holds one of its
/// objects; once the variable is defined again, it can be (ide-tooling.md,
/// "Interactive sessions"; BDFL decision, 2026-11-27).
#[test]
fn a_class_is_not_redefined_while_a_variable_holds_its_object() {
    let mut s = Session::new();
    s.ok(BOX_V1);
    s.ok("LET b AS Box = NEW Box()");
    assert_eq!(s.code(BOX_V2), "SESSION_REDEFINITION_IN_USE");
    assert_eq!(s.ok("PRINT b.label"), "b\n", "the session stays as it was");
    s.ok("LET b AS INTEGER = 0");
    s.ok(BOX_V2);
    assert_eq!(s.ok("PRINT (NEW Box()).size"), "1\n");
}

/// An object reached through an `INTERFACE` variable keeps its class: the
/// redefinition is refused and the object still answers with its own methods.
#[test]
fn a_class_is_not_redefined_while_an_interface_variable_reaches_its_object() {
    let mut s = Session::new();
    s.ok("INTERFACE Named\n    FUNCTION Size() AS INTEGER\nEND INTERFACE");
    s.ok("CLASS Box IMPLEMENTS Named\n    PRIVATE v AS STRING = \"old\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Size() AS INTEGER\n        RETURN LEN(SELF.v)\n    END FUNCTION\nEND CLASS");
    s.ok("LET n AS Named = NEW Box()");
    let redefined = "CLASS Box IMPLEMENTS Named\n    PRIVATE v AS INTEGER = 1\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Size() AS INTEGER\n        RETURN SELF.v * 1000\n    END FUNCTION\nEND CLASS";
    assert_eq!(s.code(redefined), "SESSION_REDEFINITION_IN_USE");
    assert_eq!(s.ok("PRINT n.Size()"), "3\n");
}

/// An object of a subclass is an object of its base class: the base class is
/// not defined again while a carried value reaches one, directly or through a
/// subclass of a subclass.
#[test]
fn a_base_class_is_not_redefined_while_a_variable_holds_a_subclass_object() {
    let base_v1 = "CLASS A\n    PROTECTED v AS STRING = \"old\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Size() AS INTEGER\n        RETURN LEN(SELF.v)\n    END FUNCTION\nEND CLASS";
    let base_v2 = "CLASS A\n    PROTECTED v AS INTEGER = 7\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\n    PUBLIC FUNCTION Size() AS INTEGER\n        RETURN SELF.v * 1000\n    END FUNCTION\nEND CLASS";
    let mut s = Session::new();
    s.ok(base_v1);
    s.ok("CLASS B EXTENDS A\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS");
    s.ok("CLASS C EXTENDS B\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS");
    s.ok("LET c AS C = NEW C()");
    assert_eq!(s.code(base_v2), "SESSION_REDEFINITION_IN_USE");
    assert_eq!(s.ok("PRINT c.Size()"), "3\n", "the session stays as it was");
    s.ok("LET c AS INTEGER = 0");
    s.ok(base_v2);
}

/// The type of a `POINTER` binding carries: the next turn compiles. That the
/// allocation survives the turn that made it is tested with the ARC cases below.
#[test]
fn a_pointer_binding_carries_to_later_turns() {
    let mut s = Session::new();
    s.ok("LET p AS POINTER TO INTEGER[] = NEW INTEGER[3]");
    assert_eq!(s.ok("PRINT 1"), "1\n");
}

/// An expression of an imported type binds `_` with a type the next turn
/// can read through the import alias.
#[test]
fn an_expression_of_an_imported_type_carries_as_underscore() {
    let mut s = Session::with_providers();
    s.ok("IMPORT HOST.Net AS Net");
    s.ok("Net.Address.Parse(\"127.0.0.1\")");
    assert_eq!(s.ok("PRINT 1"), "1\n");
}

/// A `CONST` whose value reads a carried variable is a local constant of the
/// turn, as in a function body, and carries like a variable.
#[test]
fn a_const_that_reads_a_variable_is_local_and_carries() {
    let mut s = Session::new();
    s.ok("LET x AS INTEGER = 1");
    s.ok("CONST y AS INTEGER = x + 1");
    assert_eq!(s.ok("PRINT y"), "2\n");
}

/// A carried constant stays constant: a later turn cannot assign it.
#[test]
fn a_carried_constant_cannot_be_assigned() {
    let mut s = Session::new();
    s.ok("LET x AS INTEGER = 1");
    s.ok("CONST y AS INTEGER = x + 1");
    let code = s.code("y = 5");
    assert_ne!(code, "", "assigning a carried constant is refused");
    assert_eq!(s.ok("PRINT y"), "2\n");
}

/// An object made by one turn survives it, with its mutations.
#[test]
fn a_class_object_survives_its_turn_with_its_mutations() {
    let mut s = Session::new();
    s.ok("CLASS Box\n    PUBLIC label AS STRING = \"b\"\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS");
    s.ok("LET b AS Box = NEW Box()");
    s.ok("b.label = \"changed\"");
    assert_eq!(s.ok("PRINT b.label"), "changed\n");
}

#[test]
fn an_allocation_survives_its_turn() {
    let mut s = Session::new();
    s.ok("LET p AS POINTER TO INTEGER[] = NEW INTEGER[3]");
    s.ok("p[1] = 7");
    assert_eq!(s.ok("PRINT p[1]"), "7\n");
}

#[test]
fn a_string_vector_keeps_its_element_mutations() {
    let mut s = Session::new();
    s.ok("LET v AS STRING[2]");
    s.ok("v[0] = \"a\"");
    assert_eq!(s.ok("PRINT v[0]"), "a\n");
}

/// A loop counter or a block variable is not a session binding.
#[test]
fn loop_and_block_variables_do_not_carry() {
    let mut s = Session::new();
    s.ok("FOR i AS INTEGER = 1 TO 2\n    LET inner AS INTEGER = i\nEND FOR");
    assert!(!s.accumulator.variables().contains_key("i"));
    assert!(!s.accumulator.variables().contains_key("inner"));
    s.ok("FOR i AS INTEGER = 1 TO 2\n    PRINT i\nEND FOR");
}

/// A variable the session drops releases its object.
#[test]
fn a_dropped_object_is_released() {
    let mut s = Session::new();
    s.ok("CLASS Box\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS");
    s.ok("LET b AS Box = NEW Box()");
    assert_eq!(s.session.arc_inspection().total_live_objects, 1);
    s.ok("LET b AS INTEGER = 1");
    s.ok("PRINT 1");
    assert_eq!(s.session.arc_inspection().total_live_objects, 0);
}

/// An object bound inside a block is released by its block, once: the
/// session does not carry it nor release it again.
#[test]
fn a_block_object_is_released_once_by_its_block() {
    let mut s = Session::new();
    s.ok("CLASS Box\n    PUBLIC FUNCTION CONSTRUCTOR()\n    END FUNCTION\nEND CLASS");
    s.ok("IF TRUE THEN\n    LET o AS Box = NEW Box()\nEND IF");
    assert!(!s.accumulator.variables().contains_key("o"));
    s.ok("PRINT 1");
    assert_eq!(s.session.arc_inspection().total_live_objects, 0);
}

/// A turn reads INPUT from the input it is given and writes its output, the
/// prompt included, to the output it is given (a terminal session).
#[test]
fn a_turn_reads_input_and_writes_its_output_through() {
    let mut accumulator = SessionAccumulator::new();
    let mut session = InteractiveSession::new(HostEnv::sandbox(Vec::new()));
    let mut output = Vec::new();
    let outcome = InteractiveCoordinator::execute_turn_with_io(
        &mut accumulator,
        &mut session,
        "LET name AS STRING = \"\"\nINPUT \"name? \", name\nPRINT \"hi \" + name",
        std::io::Cursor::new(b"Ada\n".to_vec()),
        &mut output,
    );
    assert!(matches!(outcome, TurnOutcome::Success(_)), "{outcome:?}");
    let written = String::from_utf8(output).expect("utf-8");
    assert!(written.starts_with("name? "), "{written:?}");
    assert!(written.ends_with("hi Ada\n"), "{written:?}");
}

/// The line and column of a turn's failure, in the turn as typed.
fn failure_position(outcome: TurnOutcome) -> (usize, usize, usize) {
    let diagnostic = match outcome {
        TurnOutcome::CompilationFailure(diagnostic)
        | TurnOutcome::RuntimeFailure { diagnostic, .. } => diagnostic,
        other @ TurnOutcome::Success(_) => panic!("the turn must fail: {other:?}"),
    };
    let start = diagnostic.span.start();
    (start.line, start.column, start.offset)
}

/// A diagnostic names the line and column of the turn the user typed, not
/// of the program the session builds around it (ide-tooling.md: the same
/// spans as `bni check`).
#[test]
fn a_statement_turn_reports_in_its_own_lines_and_columns() {
    let mut s = Session::new();
    assert_eq!(failure_position(s.turn("PRINT zz")), (1, 7, 6));
    s.ok("LET a AS INTEGER = 1");
    assert_eq!(
        failure_position(s.turn("IF a = 1 THEN\n    PRINT qq\nEND IF")),
        (2, 11, 24)
    );
}

#[test]
fn a_run_time_stop_reports_in_the_turn() {
    let mut s = Session::new();
    s.ok("LET z AS INTEGER = 0");
    let (line, column, _) = failure_position(s.turn("PRINT 1\nPRINT 1 DIV z"));
    assert_eq!(line, 2);
    assert!(
        column >= 7,
        "column {column} lies in the second line's expression"
    );
}

#[test]
fn a_declaration_and_an_expression_turn_report_in_the_turn() {
    let mut s = Session::new();
    let (line, column, _) =
        failure_position(s.turn("FUNCTION F() AS INTEGER\n    RETURN qq\nEND FUNCTION"));
    assert_eq!((line, column), (2, 12));
    assert_eq!(failure_position(s.turn("zz + 1")), (1, 1, 0));
}
