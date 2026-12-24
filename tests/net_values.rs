// Author: Carlos Quintella
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! The values of `HOST.Net` (an address, a prefix, an endpoint, a datagram, an
//! echo reply) live while something holds them and end with their last
//! reference: a compiled loop that makes and drops them keeps its memory flat.

#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::allow_attributes_without_reason,
    dead_code,
    unreachable_pub,
    reason = "integration tests and test helpers"
)]

#[cfg(unix)]
#[path = "support/resident.rs"]
mod resident;
#[path = "support/mod.rs"]
pub(crate) mod support;

use std::fs;
use std::process::Command;
use std::time::Duration;
use support::{TestDir, bnc, bni, compile_native, run};

const PROCESS_TIMEOUT: Duration = Duration::from_secs(60);

/// Every way a value outlives the expression that made it.
const HOLDERS: &str = r#"IMPORT HOST.Net AS Net

STRUCT Route
    name AS STRING
    target AS Net.Endpoint
    via AS Net.Address
END STRUCT

CLASS Holder
    PUBLIC address AS Net.Address
    PUBLIC STATIC last AS Net.Address OR Error = Net.Address.Parse("10.0.0.1")
    PUBLIC FUNCTION CONSTRUCTOR(address AS Net.Address)
        SELF.address = address
    END FUNCTION
END CLASS

FUNCTION Parsed(text AS STRING) AS Net.Address OR Error
    LET address AS Net.Address OR Error = Net.Address.Parse(text)
    RETURN address
END FUNCTION

FUNCTION HostOf(target AS Net.Endpoint) AS Net.Address
    LET copy AS Net.Endpoint = target
    RETURN copy.Address()
END FUNCTION

FUNCTION Known(text AS STRING) AS Net.Address
    LET address AS Net.Address OR Error = Parsed(text)
    IF address IS Error THEN
        STOP 9
    END IF
    RETURN address
END FUNCTION

FUNCTION To(text AS STRING) AS Net.Endpoint
    LET target AS Net.Endpoint OR Error = Net.Endpoint.Create(Known(text), 81)
    IF target IS Error THEN
        STOP 8
    END IF
    RETURN target
END FUNCTION

ASYNC FUNCTION Kept(text AS STRING) AS INTEGER OR Error
    LET address AS Net.Address = Known(text)
    Holder.last = address
    RETURN LEN(address.ToString())
END FUNCTION

FUNCTION Fields() AS VOID
    LET route AS Route = ["a", To("10.0.1.1"), Known("10.0.1.2")]
    LET copy AS Route = route
    route = ["b", To("10.0.2.1"), Known("10.0.2.2")]
    copy.via = Known("10.0.3.3")
    PRINT route.target.Address().ToString(), route.via.ToString(), copy.target.Address().ToString(), copy.via.ToString()

    LET holder AS Holder = NEW Holder(Known("10.0.4.1"))
    LET held AS Net.Address = holder.address
    holder.address = Known("10.0.4.2")
    holder = NEW Holder(Known("10.0.4.3"))
    PRINT held.ToString(), holder.address.ToString()

    LET list AS Net.Address[2]
    list[0] = Known("10.0.5.1")
    list[1] = Known("10.0.5.2")
    LET first AS Net.Address = list[0]
    list[0] = list[1]
    list[1] = held
    PRINT first.ToString(), list[0].ToString(), list[1].ToString()

    Holder.last = Net.Address.Parse("10.0.6.1")
    LET last AS Net.Address OR Error = Holder.last
    Holder.last = Net.Address.Parse("none")
    IF last IS Net.Address THEN
        PRINT last.ToString()
    END IF

    LET task AS Task OR Error = ASYNC Kept("10.0.7.1")
    IF task IS Error THEN
        STOP 7
    END IF
    LET size AS INTEGER OR Error = AWAIT task(20000)
    IF size IS INTEGER THEN
        PRINT size
    END IF
END FUNCTION

FUNCTION Start() AS VOID
    LET address AS Net.Address OR Error = Parsed("10.0.0.7")
    IF address IS Error THEN
        STOP 1
    END IF
    LET same AS Net.Address = address
    LET made AS Net.Endpoint OR Error = Net.Endpoint.Create(same, 80)
    IF made IS Error THEN
        STOP 2
    END IF
    LET other AS Net.Endpoint = made
    LET host AS Net.Address = HostOf(other)
    PRINT host.ToString(), other.Port(), made.Address().ToString()

    LET prefix AS Net.CIDR OR Error = Net.CIDR.Parse("10.0.0.0/8")
    IF prefix IS Error THEN
        STOP 3
    END IF
    LET network AS Net.Address = prefix.Network()
    PRINT network.ToString(), prefix.Contains(host)

    address = Parsed("192.168.0.1")
    PRINT same.ToString()
    address = Parsed("not an address")
    IF address IS Error THEN
        PRINT address.Code
    END IF
    Fields()
END FUNCTION
"#;

/// Datagrams: the packet and its source are held apart from each other.
const DATAGRAMS: &str = r#"IMPORT HOST.Net AS Net

FUNCTION Received(socket AS Net.UDPSocket) AS Net.UDPPacket OR Error
    LET packet AS Net.UDPPacket OR Error = socket.Receive(16, 5000)
    RETURN packet
END FUNCTION

FUNCTION Start() AS VOID
    LET loopback AS Net.Address OR Error = Net.Address.Parse("127.0.0.1")
    IF loopback IS Error THEN
        STOP 1
    END IF
    LET any AS Net.Endpoint OR Error = Net.Endpoint.Create(loopback, 0)
    IF any IS Error THEN
        STOP 2
    END IF
    LET socket AS Net.UDPSocket OR Error = Net.UDPBind(any)
    IF socket IS Error THEN
        STOP 3
    END IF
    LET here AS Net.Endpoint OR Error = socket.LocalEndpoint()
    IF here IS Error THEN
        STOP 4
    END IF
    LET data AS POINTER TO BYTE[] = NEW BYTE[4]
    LET total AS INTEGER = 0
    FOR i AS INTEGER = 1 TO __TURNS__
        LET sent AS INTEGER OR Error = socket.SendTo(here, data, 4)
        IF sent IS Error THEN
            STOP 5
        END IF
        LET packet AS Net.UDPPacket OR Error = Received(socket)
        IF packet IS Error THEN
            STOP 6
        END IF
        LET kept AS Net.UDPPacket = packet
        LET source AS Net.Endpoint = kept.Source()
        IF source.Port() = here.Port() AND source.Address().ToString() = "127.0.0.1" THEN
            total += packet.Size() + kept.Size()
        END IF
    END FOR
    PRINT total
END FUNCTION
"#;

/// Makes and drops one of each value per turn, the failures included.
#[cfg(unix)]
const LOOP: &str = r#"IMPORT HOST.Net AS Net

FUNCTION Turn() AS INTEGER
    LET address AS Net.Address OR Error = Net.Address.Parse("127.0.0.1")
    IF address IS Error THEN
        RETURN 0
    END IF
    LET target AS Net.Endpoint OR Error = Net.Endpoint.Create(address, 80)
    IF target IS Error THEN
        RETURN 0
    END IF
    LET prefix AS Net.CIDR OR Error = Net.CIDR.Parse("127.0.0.0/8")
    IF prefix IS Error THEN
        RETURN 0
    END IF
    LET refused AS Net.CIDR OR Error = Net.CIDR.Parse("127.0.0.1/8")
    LET network AS Net.Address = prefix.Network()
    LET host AS Net.Address = target.Address()
    IF refused IS Error AND prefix.Contains(host) AND network.IsLoopback() THEN
        RETURN 1
    END IF
    RETURN 0
END FUNCTION

FUNCTION Start() AS VOID
    LET total AS INTEGER = 0
    FOR i AS INTEGER = 1 TO __TURNS__
        total += Turn()
    END FOR
    PRINT total
END FUNCTION
"#;

/// The replies of an echo; a host that refuses one leaves an `Error` a turn.
#[cfg(unix)]
const PINGS: &str = r#"IMPORT HOST.Net AS Net

FUNCTION Start() AS VOID
    LET address AS Net.Address OR Error = Net.Address.Parse("127.0.0.1")
    IF address IS Error THEN
        STOP 1
    END IF
    LET total AS INTEGER = 0
    FOR i AS INTEGER = 1 TO __TURNS__
        LET reply AS Net.PingReply OR Error = Net.Ping(address, 1000)
        IF reply IS Net.PingReply THEN
            LET from AS Net.Address = reply.Address()
            total += LEN(from.ToString())
        ELSE
            total += 9
        END IF
    END FOR
    PRINT total
END FUNCTION
"#;

/// The output of `program` in `bni`, static `bnc` and `bnc --dynamic-libraries`.
fn outputs(name: &str, program: &str) -> Vec<(&'static str, String)> {
    let directory = TestDir::new(name).expect("directory");
    let source = directory.join("main.bn");
    fs::write(&source, program).expect("source");
    let dynamic = directory.join(format!("dynamic{}", std::env::consts::EXE_SUFFIX));
    let built = run(
        bnc()
            .arg("--dynamic-libraries")
            .arg(&source)
            .arg("-o")
            .arg(&dynamic),
        None,
        PROCESS_TIMEOUT,
    )
    .expect("run bnc");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let mut interpreted = bni();
    interpreted.arg("run").arg(&source);
    [
        ("bni", interpreted),
        ("bnc", Command::new(compile_native(&source, &directory))),
        ("bnc --dynamic-libraries", Command::new(&dynamic)),
    ]
    .into_iter()
    .map(|(mode, mut command)| {
        let output = run(&mut command, None, PROCESS_TIMEOUT).expect("run the program");
        assert!(
            output.status.success(),
            "{mode}: {:?} {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        (mode, String::from_utf8_lossy(&output.stdout).into_owned())
    })
    .collect()
}

#[test]
fn a_value_stays_readable_while_something_holds_it() {
    for (mode, output) in outputs("net-value-holders", HOLDERS) {
        assert_eq!(
            output,
            "10.0.0.7 80 10.0.0.7\n10.0.0.0 TRUE\n10.0.0.7\n1\n10.0.2.1 10.0.2.2 10.0.1.1 10.0.3.3\n10.0.4.1 10.0.4.3\n10.0.5.1 10.0.5.2 10.0.4.1\n10.0.6.1\n8\n",
            "{mode}"
        );
    }
}

#[test]
fn a_datagram_stays_readable_while_something_holds_it() {
    let program = DATAGRAMS.replace("__TURNS__", "300");
    for (mode, output) in outputs("net-datagrams", &program) {
        assert_eq!(output, "2400\n", "{mode}");
    }
}

/// The peak memory of `program` compiled with `turns` turns.
#[cfg(unix)]
fn peak(program: &str, turns: u32) -> i64 {
    let directory = TestDir::new("net-value-memory").expect("directory");
    let source = directory.join("main.bn");
    fs::write(&source, program.replace("__TURNS__", &turns.to_string())).expect("source");
    let artifact = compile_native(&source, &directory);
    let (status, peak) =
        resident::peak_resident_bytes(Command::new(&artifact).stdout(std::process::Stdio::null()));
    assert_eq!(status, 0, "the program exited cleanly");
    peak
}

#[cfg(unix)]
#[test]
fn a_compiled_loop_that_drops_its_values_keeps_memory_flat() {
    /// One text kept per turn is more than 2 MB between the two runs.
    const ALLOWED_GROWTH_BYTES: i64 = 1024 * 1024;
    for (name, program) in [("values", LOOP), ("datagrams", DATAGRAMS), ("pings", PINGS)] {
        let (few, many) = (peak(program, 5_000), peak(program, 50_000));
        assert!(
            many - few < ALLOWED_GROWTH_BYTES,
            "{name}: 5,000 turns peak at {few} bytes, 50,000 at {many}"
        );
    }
}
