// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! `--sandbox` on every platform: the program reads the directory it is in, and
//! neither reads another one nor starts a program of the system. Links and roots
//! are in `fs_directories_policy.rs`, for Unix.

use super::support::{TestDir, bnc, bni, run};
use std::fs;
use std::process::Command;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(30);
#[cfg(unix)]
const SYSTEM_PROGRAM: &str = "/bin/sh";
#[cfg(windows)]
const SYSTEM_PROGRAM: &str = r"C:\Windows\System32\cmd.exe";
const PROGRAM: &str = r#"IMPORT HOST.FileSystem AS FS
IMPORT HOST.Exec AS Exec

FUNCTION Start() AS VOID
    FOR i AS INTEGER = 1 TO 2
        LET read AS FS.File OR Error = FS.Open(HOST.Args[i] + "/data.txt", FS.READ)
        IF read IS Error THEN
            PRINT "refused", read.Code = FS.POLICY_DENIED
        ELSE
            PRINT "read"
        END IF
    END FOR
    LET none AS STRING[0]
    LET started AS Exec.Result OR Error = Exec.Run(HOST.Args[3], none)
    PRINT "refused", started IS Error
    IF started IS Error THEN
        PRINT started.Code = Exec.POLICY_DENIED
    END IF
END FUNCTION
"#;

#[test]
fn sandbox_refuses_what_is_outside_on_every_platform() {
    let directory = TestDir::new("sandbox-outside").expect("directory");
    let (program, outside) = (directory.join("program"), directory.join("outside"));
    for folder in [&program, &outside] {
        fs::create_dir(folder).expect("folder");
        fs::write(folder.join("data.txt"), "data").expect("data");
    }
    let source = program.join("main.bn");
    fs::write(&source, PROGRAM).expect("source");
    let mut interpreted = bni();
    interpreted
        .args(["run", "--sandbox"])
        .arg(&source)
        .arg("--");
    let mut runs = vec![interpreted];
    for (mode, linking) in [("static", None), ("dynamic", Some("--dynamic-libraries"))] {
        let artifact = program.join(format!("{mode}{}", std::env::consts::EXE_SUFFIX));
        let built = bnc()
            .arg("--sandbox")
            .args(linking)
            .arg(&source)
            .arg("-o")
            .arg(&artifact)
            .output()
            .expect("run bnc");
        assert!(built.status.success(), "{mode}: {built:?}");
        runs.push(Command::new(artifact));
    }
    for mut command in runs {
        command.args([&program, &outside]).arg(SYSTEM_PROGRAM);
        let output = run(&mut command, None, LIMIT).expect("run");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            "read\nrefused TRUE\nrefused TRUE\nTRUE\n",
            "{command:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
