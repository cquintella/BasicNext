// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! A class imported from a module of the program is that class in every mode,
//! also when a library has a class of the same name.

use super::support::assert_modules_print;

/// The names of the classes of `BNDispatch`.
const NAMES: [&str; 6] = ["Queue", "Ticket", "Group", "Barrier", "Semaphore", "Mutex"];

fn module(name: &str) -> String {
    format!(
        "EXPORT CLASS {name}\n    PUBLIC n AS INTEGER\n\n    \
         PUBLIC FUNCTION CONSTRUCTOR(n AS INTEGER)\n        SELF.n = n\n    END FUNCTION\n\
         END CLASS\n\n\
         EXPORT STRUCT Pair\n    held AS {name} OR NULL = NULL\nEND STRUCT\n\n\
         EXPORT FUNCTION Inside(b AS BOOLEAN) AS {name} OR STRING\n    IF b THEN\n        \
         RETURN NEW {name}(5)\n    END IF\n    RETURN \"text\"\nEND FUNCTION\n"
    )
}

fn program(name: &str) -> String {
    format!(
        "IMPORT lib AS L\n\n\
         FUNCTION Pick(b AS BOOLEAN) AS L.{name} OR STRING\n    IF b THEN\n        \
         RETURN NEW L.{name}(3)\n    END IF\n    RETURN \"text\"\nEND FUNCTION\n\n\
         FUNCTION Show(p AS L.{name} OR STRING) AS VOID\n    IF p IS L.{name} THEN\n        \
         PRINT p.n\n    ELSE\n        PRINT p\n    END IF\nEND FUNCTION\n\n\
         FUNCTION Start() AS VOID\n    LET q AS L.{name} = NEW L.{name}(2)\n    \
         LET held AS L.{name}[2] = [q, q]\n    LET pair AS L.Pair\n    pair.held = q\n    \
         LET kept AS L.{name} OR NULL = pair.held\n    PRINT q, q.n, held[1].n\n    \
         IF kept IS L.{name} THEN\n        PRINT kept.n\n    END IF\n    Show(Pick(TRUE))\n    \
         Show(Pick(FALSE))\n    Show(L.Inside(TRUE))\n    Show(L.Inside(FALSE))\nEND FUNCTION\n"
    )
}

#[test]
fn an_imported_class_may_have_the_name_of_a_library_class() {
    for name in NAMES {
        assert_modules_print(
            &format!("imported-{name}"),
            &[("lib.bn", &module(name))],
            &program(name),
            &format!("{name} 2 2\n2\n3\ntext\n5\ntext\n"),
        );
    }
}
