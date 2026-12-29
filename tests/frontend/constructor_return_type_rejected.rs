// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `0.7.ebnf` (`constructor-declaration` and `destructor-declaration`) has no
//! return type clause: `AS <type>` or any other trailing token after `)` on a
//! `CONSTRUCTOR` or `DESTRUCTOR` must fail `bni check`, `bni run`, and `bnc`
//! identically, while `AS` inside a `FUNCTION(...) AS ...` parameter type stays
//! valid.

use std::fs;
use std::process::Command;
use std::time::Duration;

use super::support::{TestDir, bnc, bni, run};

const TIMEOUT: Duration = Duration::from_secs(60);

const REJECT_CASES: &[(&str, &str, &str, &str)] = &[
    (
        "ctor-void-or-error",
        r"CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR() AS VOID OR Error
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET b AS Box = NEW Box()
END FUNCTION
",
        "CONSTRUCTOR",
        ":2:35",
    ),
    (
        "ctor-void",
        r"CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR() AS VOID
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET b AS Box = NEW Box()
END FUNCTION
",
        "CONSTRUCTOR",
        ":2:35",
    ),
    (
        "ctor-integer-with-param",
        r"CLASS Box
    PUBLIC x AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(v AS INTEGER) AS INTEGER
        SELF.x = v
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
    LET b AS Box = NEW Box(1)
END FUNCTION
",
        "CONSTRUCTOR",
        ":3:47",
    ),
    (
        "ctor-fn-param-with-trailing-return",
        r"CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR(f AS FUNCTION(INTEGER) AS INTEGER) AS VOID
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "CONSTRUCTOR",
        ":2:68",
    ),
    (
        "ctor-trailing-junk",
        r"CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR() extra
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "CONSTRUCTOR",
        ":2:35",
    ),
    (
        "native-bodyless-ctor-return",
        r"CLASS Handle EXTENDS HOST.NativeHandle
    PUBLIC FUNCTION CONSTRUCTOR() AS VOID OR Error
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "CONSTRUCTOR",
        ":2:35",
    ),
    (
        "dtor-void",
        r"CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR() AS VOID
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "DESTRUCTOR",
        ":4:34",
    ),
    (
        "dtor-void-or-error",
        r"CLASS Box
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
    PUBLIC FUNCTION DESTRUCTOR() AS VOID OR Error
    END FUNCTION
END CLASS
FUNCTION Start() AS VOID
END FUNCTION
",
        "DESTRUCTOR",
        ":4:34",
    ),
];

const VALID_CONTROL: &str = r#"FUNCTION Double(x AS INTEGER) AS INTEGER
    RETURN x * 2
END FUNCTION

CLASS Runner
    PUBLIC value AS INTEGER

    PUBLIC FUNCTION CONSTRUCTOR(f AS FUNCTION(INTEGER) AS INTEGER, seed AS INTEGER)
        SELF.value = f(seed)
    END FUNCTION

    PUBLIC FUNCTION DESTRUCTOR()
        PRINT "done", SELF.value
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET r AS Runner = NEW Runner(Double, 21)
    PRINT r.value
END FUNCTION
"#;

#[test]
fn constructor_return_type_rejected_on_bni_and_bnc() {
    for (label, source, expected_member, expected_pos) in REJECT_CASES {
        let dir = TestDir::new(&format!("ctor-ret-{label}")).expect("test dir");
        let main = dir.join("main.bn");
        fs::write(&main, source).expect("write main.bn");

        let check = run(bni().arg("check").arg(&main), None, TIMEOUT).expect("bni check");
        assert!(
            !check.status.success(),
            "case {label}: bni check unexpectedly accepted invalid declaration"
        );
        let check_err = format!(
            "{}{}",
            String::from_utf8_lossy(&check.stdout),
            String::from_utf8_lossy(&check.stderr)
        )
        .replace("\r\n", "\n");
        assert!(
            check_err.contains("E0101")
                && check_err.contains(expected_member)
                && check_err.contains(expected_pos),
            "case {label}: expected E0101 blaming {expected_member} at {expected_pos}, got:\n{check_err}"
        );

        let run_out = run(bni().arg("run").arg(&main), None, TIMEOUT).expect("bni run");
        assert!(
            !run_out.status.success(),
            "case {label}: bni run unexpectedly accepted invalid declaration"
        );
        let run_err = format!(
            "{}{}",
            String::from_utf8_lossy(&run_out.stdout),
            String::from_utf8_lossy(&run_out.stderr)
        )
        .replace("\r\n", "\n");
        assert_eq!(
            run_err, check_err,
            "case {label}: bni run and bni check diagnostics must match"
        );

        let binary = dir.join(format!("reject_{label}{}", std::env::consts::EXE_SUFFIX));
        let compile = run(bnc().arg(&main).arg("-o").arg(&binary), None, TIMEOUT).expect("bnc");
        assert!(
            !compile.status.success(),
            "case {label}: bnc unexpectedly accepted invalid declaration"
        );
        let compile_err = format!(
            "{}{}",
            String::from_utf8_lossy(&compile.stdout),
            String::from_utf8_lossy(&compile.stderr)
        )
        .replace("\r\n", "\n");
        assert_eq!(
            compile_err, check_err,
            "case {label}: bnc and bni check diagnostics must match"
        );
    }

    let dir = TestDir::new("ctor-ret-valid-control").expect("test dir");
    let main = dir.join("main.bn");
    fs::write(&main, VALID_CONTROL).expect("write control");
    let interpreted = run(bni().arg("run").arg(&main), None, TIMEOUT).expect("bni run");
    assert!(
        interpreted.status.success(),
        "valid control failed on bni: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    let binary = dir.join(format!("control{}", std::env::consts::EXE_SUFFIX));
    let built = run(bnc().arg(&main).arg("-o").arg(&binary), None, TIMEOUT).expect("bnc");
    assert!(
        built.status.success(),
        "valid control failed on bnc: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let compiled = run(&mut Command::new(&binary), None, TIMEOUT).expect("run compiled");
    assert!(compiled.status.success(), "compiled control failed");
    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout).replace("\r\n", "\n"),
        "42\ndone 42\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&compiled.stdout).replace("\r\n", "\n"),
        "42\ndone 42\n"
    );
}
