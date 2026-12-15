// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Verifies that consolidated `HOST` operation names in `bn_catalog::modules`
//! preserve their exact published names across `bni` and `bnc`, and that no
//! `HOST.FileSystem.` or `HOST.Net.` operation exemptions remain in
//! `tests/shared_logic.allow`.

#![allow(
    clippy::panic,
    clippy::expect_used,
    unreachable_pub,
    reason = "integration test suite"
)]

#[path = "support/mod.rs"]
mod support;

use std::fs;
use std::process::Command;
use std::time::Duration;

use support::{TestDir, bnc, bni, run, workspace_root};

const TOOL_TIMEOUT: Duration = Duration::from_secs(60);

#[test]
fn host_ops_keep_exact_published_names() {
    assert_eq!(
        bn_catalog::modules::OPERATION_FS_DELETE_FILE,
        "HOST.FileSystem.DeleteFile"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_ADDRESSES_COUNT,
        "HOST.Net.Addresses.Count"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_TCP_LISTENER_ACCEPT,
        "HOST.Net.TCPListener.Accept"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_TCP_LISTENER_LOCAL_ENDPOINT,
        "HOST.Net.TCPListener.LocalEndpoint"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_TCP_STREAM_LOCAL_ENDPOINT,
        "HOST.Net.TCPStream.LocalEndpoint"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_TCP_STREAM_REMOTE_ENDPOINT,
        "HOST.Net.TCPStream.RemoteEndpoint"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_TCP_STREAM_WRITE,
        "HOST.Net.TCPStream.Write"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_UDP_PACKET_COPY_TO,
        "HOST.Net.UDPPacket.CopyTo"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_UDP_PACKET_SOURCE,
        "HOST.Net.UDPPacket.Source"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_LOCAL_ENDPOINT,
        "HOST.Net.UDPSocket.LocalEndpoint"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_RECEIVE,
        "HOST.Net.UDPSocket.Receive"
    );
    assert_eq!(
        bn_catalog::modules::OPERATION_NET_UDP_SOCKET_SEND_TO,
        "HOST.Net.UDPSocket.SendTo"
    );
}

#[test]
fn shared_logic_allowlist_has_no_host_operation_exemptions() {
    let allowlist = fs::read_to_string(workspace_root().join("tests/shared_logic.allow"))
        .expect("read shared_logic.allow");
    for line in allowlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        assert!(
            !trimmed.contains("HOST.FileSystem.") && !trimmed.contains("HOST.Net."),
            "unexpected HOST operation exemption in shared_logic.allow: {trimmed}"
        );
    }
}

#[test]
fn delete_file_reports_canonical_operation_on_both_backends() {
    let program = "\
IMPORT HOST.FileSystem AS FS

FUNCTION Start() AS VOID
    LET res AS VOID OR Error = FS.DeleteFile(\"does-not-exist.txt\")
    IF res IS Error THEN
        PRINT res.Operation
    ELSE
        PRINT \"unexpected-ok\"
    END IF
END FUNCTION
";
    let dir = TestDir::new("core-host-delete").expect("create test directory");
    let main_bn = dir.join("main.bn");
    fs::write(&main_bn, program).expect("write main.bn");

    let interpreted = run(
        bni().current_dir(dir.path()).arg("run").arg(&main_bn),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run bni");
    assert_eq!(
        interpreted.status.code(),
        Some(0),
        "bni failed: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert!(
        interpreted.stderr.is_empty(),
        "bni unexpected stderr: {}",
        String::from_utf8_lossy(&interpreted.stderr)
    );

    let binary = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let compiled = run(
        bnc()
            .current_dir(dir.path())
            .arg(&main_bn)
            .arg("-o")
            .arg(&binary),
        None,
        TOOL_TIMEOUT,
    )
    .expect("compile bnc");
    assert!(
        compiled.status.success(),
        "bnc failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let native_run = run(
        Command::new(&binary).current_dir(dir.path()),
        None,
        TOOL_TIMEOUT,
    )
    .expect("run compiled artifact");
    assert_eq!(
        native_run.status.code(),
        Some(0),
        "bnc binary failed: {}",
        String::from_utf8_lossy(&native_run.stderr)
    );
    assert!(
        native_run.stderr.is_empty(),
        "bnc unexpected stderr: {}",
        String::from_utf8_lossy(&native_run.stderr)
    );

    let expected = format!("{}\n", bn_catalog::modules::OPERATION_FS_DELETE_FILE);
    assert_eq!(String::from_utf8_lossy(&interpreted.stdout), expected);
    assert_eq!(String::from_utf8_lossy(&native_run.stdout), expected);
}
