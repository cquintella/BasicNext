// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

use crate::support;

const PRINT_ALL_VECTORS_PROGRAM: &str = r#"STRUCT Pair
    a AS INTEGER = 1
    b AS INTEGER = 2
END STRUCT

CLASS Item
    PUBLIC id AS INTEGER
    PUBLIC FUNCTION CONSTRUCTOR(id AS INTEGER)
        SELF.id = id
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET texts AS STRING[3] = ["x", "", "hello world"]
    PRINT texts

    LET n AS INTEGER = 2
    LET dynTexts AS STRING[n]
    dynTexts[0] = "a" + "b"
    dynTexts[1] = "cd"
    PRINT dynTexts

    LET f64s AS FLOAT[3] = [1.5, -0.0, 2.0]
    LET f32s AS FLOAT32[2] = [0.5 AS FLOAT32, (-2.25) AS FLOAT32]
    PRINT f64s
    PRINT f32s

    LET bytes AS BYTE[2] = [0 AS BYTE, 255 AS BYTE]
    LET i8s AS INT8[2] = [(-128) AS INT8, 127 AS INT8]
    LET i16s AS INT16[2] = [(-32768) AS INT16, 32767 AS INT16]
    LET u16s AS UINT16[2] = [0 AS UINT16, 65535 AS UINT16]
    LET i32s AS INTEGER[3] = [-1, 0, 42]
    LET u32s AS UINT32[2] = [0 AS UINT32, 4000000000 AS UINT32]
    LET i64s AS INT64[2] = [(-9000000000000) AS INT64, 9000000000000 AS INT64]
    LET u64s AS UINT64[2] = [0 AS UINT64, 18000000000000000000 AS UINT64]
    PRINT bytes
    PRINT i8s
    PRINT i16s
    PRINT u16s
    PRINT i32s
    PRINT u32s
    PRINT i64s
    PRINT u64s

    LET flags AS BOOLEAN[3] = [TRUE, FALSE, TRUE]
    PRINT flags

    LET dates AS DATE[2] = [Date.Parse("2026-12-28"), Date.Parse("2000-01-05")]
    LET times AS TIME[2] = [Time.Parse("09:05:03.007"), Time.Parse("23:59:59.999")]
    LET zones AS TIMEZONE[2] = [TimeZone.Parse("UTC"), TimeZone.Parse("America/Sao_Paulo")]
    PRINT dates
    PRINT times
    PRINT zones

    LET pairs AS Pair[2]
    LET dynPairs AS Pair[n]
    LET items AS Item[2] = [NEW Item(1), NEW Item(2)]
    LET optVec AS STRING[2] OR NULL = ["hi", "there"]
    PRINT pairs
    PRINT dynPairs
    PRINT items
    PRINT optVec
    optVec = NULL
    PRINT optVec

    LET emptyInts AS INTEGER[0]
    LET emptyTexts AS STRING[0]
    LET zero AS INTEGER = 0
    LET emptyDyn AS STRING[zero]
    LET emptyRows AS INTEGER[2][0]
    LET zeroRows AS INTEGER[0][2]
    PRINT emptyInts, emptyTexts, emptyDyn, emptyRows, zeroRows

    LET grid AS INTEGER[2][3] = [[1, 2, 3], [4, 5, 6]]
    LET words AS STRING[2][2] = [["a", "b"], ["c", "d"]]
    LET floats AS FLOAT[2][2] = [[1.0, 2.5], [3.5, 4.0]]
    LET pairGrid AS Pair[2][2]
    LET cube AS INTEGER[2][2][2] = [[[1, 2], [3, 4]], [[5, 6], [7, 8]]]
    PRINT grid
    PRINT words
    PRINT floats
    PRINT pairGrid
    PRINT cube
END FUNCTION
"#;

#[test]
fn print_vectors_matches_spec_across_all_types_and_dimensions() {
    let expected = "\
[x, , hello world]
[ab, cd]
[1.5, -0.0, 2.0]
[0.5, -2.25]
[0, 255]
[-128, 127]
[-32768, 32767]
[0, 65535]
[-1, 0, 42]
[0, 4000000000]
[-9000000000000, 9000000000000]
[0, 18000000000000000000]
[TRUE, FALSE, TRUE]
[2026-12-28, 2000-01-05]
[09:05:03.007, 23:59:59.999]
[UTC, America/Sao_Paulo]
[Pair, Pair]
[Pair, Pair]
[Item, Item]
[hi, there]
NULL
[] [] [] [[], []] []
[[1, 2, 3], [4, 5, 6]]
[[a, b], [c, d]]
[[1.0, 2.5], [3.5, 4.0]]
[[Pair, Pair], [Pair, Pair]]
[[[1, 2], [3, 4]], [[5, 6], [7, 8]]]
";
    support::assert_all_print("print-all-vectors", PRINT_ALL_VECTORS_PROGRAM, expected);
}

#[test]
fn print_vectors_declares_runtime_helpers_for_standalone_vector_prints() {
    support::assert_all_print(
        "print-float-vector-only",
        "FUNCTION Start() AS VOID\n    LET xs AS FLOAT[2] = [1.5, 2.5]\n    PRINT xs\nEND FUNCTION\n",
        "[1.5, 2.5]\n",
    );
    support::assert_all_print(
        "print-temporal-vector-only",
        "FUNCTION Start() AS VOID\n    LET ds AS DATE[1] = [Date.Parse(\"2026-12-28\")]\n    PRINT ds\nEND FUNCTION\n",
        "[2026-12-28]\n",
    );
    support::assert_all_print(
        "print-time-vector-only",
        "FUNCTION Start() AS VOID\n    LET ts AS TIME[1] = [Time.Parse(\"09:05:03.007\")]\n    PRINT ts\nEND FUNCTION\n",
        "[09:05:03.007]\n",
    );
}

const TIMEZONE_VECTOR_DEFAULTS_PROGRAM: &str = r#"FUNCTION Start() AS VOID
    LET fixed AS TIMEZONE[2]
    PRINT fixed
    LET n AS INTEGER = 2
    LET dynamic AS TIMEZONE[n]
    PRINT dynamic
    LET nested AS TIMEZONE[2][2]
    PRINT nested
    LET grid AS TIMEZONE[2][2] = [[TimeZone.Parse("America/Sao_Paulo"), TimeZone.Parse("UTC")], [TimeZone.Parse("Asia/Tokyo"), TimeZone.Parse("UTC")]]
    PRINT grid
    LET dates AS DATE[2]
    PRINT dates
    LET times AS TIME[2]
    PRINT times
    LET stamps AS TIMESTAMP[2]
    PRINT stamps
    LET nestedDates AS DATE[2][2]
    PRINT nestedDates
END FUNCTION
"#;

#[test]
fn timezone_vector_defaults_match_all_backends() {
    support::assert_all_print(
        "timezone-vector-defaults",
        TIMEZONE_VECTOR_DEFAULTS_PROGRAM,
        "\
[UTC, UTC]
[UTC, UTC]
[[UTC, UTC], [UTC, UTC]]
[[America/Sao_Paulo, UTC], [Asia/Tokyo, UTC]]
[1970-01-01, 1970-01-01]
[00:00:00.000, 00:00:00.000]
[0, 0]
[[1970-01-01, 1970-01-01], [1970-01-01, 1970-01-01]]
",
    );
}

const POLYMORPHIC_VECTOR_PRINT_PROGRAM: &str = r"CLASS Animal
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS Dog EXTENDS Animal
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

CLASS Cat EXTENDS Animal
    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION Start() AS VOID
    LET animals AS Animal[2] = [NEW Dog(), NEW Cat()]
    PRINT animals
    EPRINT animals
    LET maybe AS Animal OR NULL = NEW Dog()
    PRINT maybe
    LET direct AS Animal = NEW Cat()
    PRINT direct
END FUNCTION
";

#[test]
fn polymorphic_vector_print_matches_all_backends() {
    use std::{process::Command, time::Duration};
    let directory = support::TestDir::new("polymorphic-vector-print").expect("directory");
    let source = directory.join("main.bn");
    std::fs::write(&source, POLYMORPHIC_VECTOR_PRINT_PROGRAM).expect("write program");
    let timeout = Duration::from_secs(60);
    let mut commands = Vec::new();
    let mut interpreted = support::bni();
    interpreted.arg("run").arg(&source);
    commands.push(("bni", interpreted));
    for (mode, options) in [
        ("bnc", &[][..]),
        ("bnc-dynamic", &["--dynamic-libraries"][..]),
    ] {
        let artifact = directory.join(format!("poly-{mode}{}", std::env::consts::EXE_SUFFIX));
        let mut build = support::bnc();
        build.args(options).arg(&source).arg("-o").arg(&artifact);
        let compiled = support::run(&mut build, None, timeout).expect("run bnc");
        assert!(
            compiled.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        commands.push((mode, Command::new(&artifact)));
    }
    for (mode, mut command) in commands {
        let output = support::run(&mut command, None, timeout).expect("run program");
        assert!(
            output.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "[Dog, Cat]\nDog\nCat\n",
            "{mode} stdout"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "[Dog, Cat]\n",
            "{mode} stderr"
        );
    }
}
