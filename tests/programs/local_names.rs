// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A parameter or a local binding hides a `CONST`, `FUNCTION`, `CLASS` or
//! import of the module that has the same name: the function reads its own.

use crate::support;
use std::fmt::Write as _;

const PROGRAM: &str = r#"IMPORT HOST.Console AS Console

CONST size = 7
CONST label = 8

CLASS Box
    PUBLIC size AS INTEGER = 4

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION

    PUBLIC FUNCTION Grow(size AS INTEGER) AS INTEGER
        SELF.size = SELF.size + size
        RETURN SELF.size
    END FUNCTION
END CLASS

FUNCTION Seven() AS INTEGER
    RETURN 7
END FUNCTION

FUNCTION One() AS INTEGER
    RETURN 1
END FUNCTION

FUNCTION Parameter(size AS INTEGER, label AS STRING) AS STRING
    RETURN label + STR(size)
END FUNCTION

FUNCTION Callback(Seven AS FUNCTION() AS INTEGER) AS INTEGER
    LET kept AS FUNCTION() AS INTEGER = Seven
    RETURN Seven() * 10 + kept()
END FUNCTION

FUNCTION Class(Box AS INTEGER, Console AS INTEGER) AS INTEGER
    RETURN Box + Console
END FUNCTION

FUNCTION Copy(value AS INTEGER) AS INTEGER
    LET size AS INTEGER = value
    size++
    RETURN size
END FUNCTION

FUNCTION Start() AS VOID
    PRINT Parameter(1, "n"), Callback(One), Class(2, 3), Copy(1)
    LET box AS Box = NEW Box()
    PRINT box.Grow(2), box.size
    FOR size AS INTEGER = 0 TO 1
        PRINT size
    END FOR
    LET found AS INTEGER OR NULL = 3
    IF found IS INTEGER AS size THEN
        PRINT size
    END IF
    IF TRUE THEN
        CONST size = 2
        PRINT size
        LET Seven AS FUNCTION() AS INTEGER = One
        PRINT Seven()
    END IF
    PRINT size, label, Seven()
END FUNCTION
"#;

const OUTPUT: &str = "n1 11 5 2\n6 6\n0\n1\n3\n2\n1\n7 8 7\n";

#[test]
fn local_names_hide_the_names_of_the_module() {
    support::assert_all_print("local-names", PROGRAM, OUTPUT);
}

/// The short names of the `HOST.Net` types, which are only types of the host
/// when written with their module.
const HOST_NAMES: [&str; 9] = [
    "Address",
    "Addresses",
    "CIDR",
    "Endpoint",
    "PingReply",
    "TCPListener",
    "TCPStream",
    "UDPPacket",
    "UDPSocket",
];

#[test]
fn local_classes_may_have_the_name_of_a_host_type() {
    let mut program = String::new();
    let mut body = String::new();
    let mut expected = String::new();
    for (index, name) in HOST_NAMES.iter().enumerate() {
        write!(program,
            "CLASS {name}\n    PUBLIC n AS INTEGER = {index}\n    PUBLIC FUNCTION CONSTRUCTOR()\n    \
             END FUNCTION\nEND CLASS\n\n\
             FUNCTION Keep{index}(v AS {name}) AS {name} OR NULL\n    RETURN v\nEND FUNCTION\n\n"
        ).expect("text");
        write!(body,
            "    LET v{index} AS {name} = NEW {name}()\n    PRINT v{index}, Keep{index}(v{index}), v{index}.n\n"
        ).expect("text");
        writeln!(expected, "{name} {name} {index}").expect("text");
    }
    writeln!(program, "FUNCTION Start() AS VOID\n{body}END FUNCTION").expect("text");
    support::assert_all_print("host-names", &program, &expected);
}

/// The built-in functions that are not reserved words, each with the type of
/// its argument and one value of it.
const BUILTINS: [(&str, &str, &str); 6] = [
    ("ASC", "STRING", "\"A\""),
    ("CHAR", "INTEGER", "66"),
    ("VAL", "STRING", "\"1\""),
    ("STR", "INTEGER", "7"),
    ("TYPEOF", "INTEGER", "7"),
    ("RequireLive", "BOOLEAN", "FALSE"),
];

#[test]
fn a_local_named_as_builtin_is_what_its_call_runs() {
    let mut program = String::new();
    let mut body = String::new();
    let mut expected = String::new();
    for (index, (name, ty, argument)) in BUILTINS.iter().enumerate() {
        write!(
            program,
            "FUNCTION Mine{index}(x AS {ty}) AS INTEGER\n    RETURN {index}\nEND FUNCTION\n\n\
             FUNCTION Parameter{index}({name} AS FUNCTION({ty}) AS INTEGER) AS INTEGER\n    \
             LET kept AS FUNCTION({ty}) AS INTEGER = {name}\n    \
             RETURN {name}({argument}) * 10 + kept({argument})\nEND FUNCTION\n\n"
        )
        .expect("text");
        write!(
            body,
            "    PRINT Parameter{index}(Mine{index})\n    IF TRUE THEN\n        \
             LET {name} AS FUNCTION({ty}) AS INTEGER = Mine{index}\n        \
             PRINT {name}({argument})\n    END IF\n"
        )
        .expect("text");
        write!(expected, "{}\n{index}\n", index * 11).expect("text");
    }
    write!(
        program,
        "FUNCTION Start() AS VOID\n{body}    RequireLive(TRUE)\n    \
         PRINT STR(7), TYPEOF(7), ASC(\"A\"), CHAR(66), VAL(\"1\")\nEND FUNCTION\n"
    )
    .expect("text");
    expected.push_str("7 INT32 65 B 1.0\n");
    support::assert_all_print("local-builtin-names", &program, &expected);
}
