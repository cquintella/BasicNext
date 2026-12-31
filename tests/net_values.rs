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

    LET task AS Task OR Error = ASYNC(Kept, "10.0.7.1")
    IF task IS Error THEN
        STOP 7
    END IF
    LET size AS INTEGER OR Error = AWAIT(task, 20000)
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

/// Each value of the host, before and after `IS` tells it from an `Error`.
const PRINTED: &str = r#"IMPORT HOST.FileSystem AS FS
IMPORT HOST.Net AS Net

ASYNC FUNCTION One() AS INTEGER OR Error
    RETURN 1
END FUNCTION

FUNCTION Start() AS VOID
    LET address AS Net.Address OR Error = Net.Address.Parse("127.0.0.1")
    LET prefix AS Net.CIDR OR Error = Net.CIDR.Parse("10.0.0.0/8")
    LET found AS Net.Addresses OR Error = Net.Resolve("localhost", 5000)
    PRINT address, prefix, found
    IF address IS Error OR prefix IS Error OR found IS Error THEN
        STOP 1
    END IF
    PRINT address, prefix, found, address.ToString()
    LET place AS Net.Endpoint OR Error = Net.Endpoint.Create(address, 0)
    PRINT place
    IF place IS Error THEN
        STOP 2
    END IF
    PRINT place
    LET socket AS Net.UDPSocket OR Error = Net.UDPBind(place)
    LET listener AS Net.TCPListener OR Error = Net.TCPListen([place], 4)
    PRINT socket, listener
    IF socket IS Error OR listener IS Error THEN
        STOP 3
    END IF
    PRINT socket, listener
    LET here AS Net.Endpoint OR Error = listener.LocalEndpoint()
    LET own AS Net.Endpoint OR Error = socket.LocalEndpoint()
    IF here IS Error OR own IS Error THEN
        STOP 4
    END IF
    LET stream AS Net.TCPStream OR Error = Net.TCPConnect(here, 5000)
    PRINT stream
    IF stream IS Error THEN
        STOP 5
    END IF
    PRINT stream
    LET data AS POINTER TO BYTE[] = NEW BYTE[4]
    LET sent AS INTEGER OR Error = socket.SendTo(own, data, 4)
    LET packet AS Net.UDPPacket OR Error = socket.Receive(16, 5000)
    PRINT sent, packet
    IF packet IS Error THEN
        STOP 6
    END IF
    PRINT packet
    LET reply AS Net.PingReply OR Error = Net.Ping(address, 2000)
    IF reply IS Net.PingReply THEN
        PRINT reply
    ELSE
        PRINT "HOST.Net.PingReply"
    END IF
    LET file AS FS.File OR Error = FS.Open("__SOURCE__", FS.READ)
    PRINT file
    IF file IS Error THEN
        STOP 7
    END IF
    PRINT file
    file.Close()
    LET task AS Task OR Error = ASYNC(One)
    PRINT task
    IF task IS Error THEN
        STOP 8
    END IF
    PRINT task
    LET result AS INTEGER OR Error = AWAIT(task, 5000)
    PRINT result
    PRINT Net.Address.Parse("none"), Net.Resolve("", 5000)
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

#[test]
fn print_of_a_host_value_writes_its_type_name() {
    let directory = TestDir::new("net-print-file").expect("directory");
    let file = directory.join("file.txt");
    fs::write(&file, "text").expect("write the file");
    let path = file.display().to_string().replace('\\', "/");
    let printed = outputs("net-print", &PRINTED.replace("__SOURCE__", &path));
    let (_, interpreted) = &printed[0];
    let names = "HOST.Net.Address HOST.Net.CIDR HOST.Net.Addresses\n\
        HOST.Net.Address HOST.Net.CIDR HOST.Net.Addresses 127.0.0.1\n\
        HOST.Net.Endpoint\nHOST.Net.Endpoint\n\
        HOST.Net.UDPSocket HOST.Net.TCPListener\nHOST.Net.UDPSocket HOST.Net.TCPListener\n\
        HOST.Net.TCPStream\nHOST.Net.TCPStream\n\
        4 HOST.Net.UDPPacket\nHOST.Net.UDPPacket\nHOST.Net.PingReply\nFS.File\nFS.File\nTask\nTask\n1\n\
        Error 1 in HOST.Net.Address.Parse: ";
    for (mode, output) in &printed {
        assert!(output.starts_with(names), "{mode}: {output}");
        assert_eq!(output, interpreted, "{mode}");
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

const NET_OPTIONAL_AND_VECTOR: &str = r#"IMPORT HOST.Net AS Net

STRUCT NetRecord
    addr AS Net.Address OR NULL = NULL
    endpoint AS Net.Endpoint OR NULL = NULL
    addrs AS Net.Addresses OR NULL = NULL
END STRUCT

CLASS NetBox
    PUBLIC addr AS Net.Address OR NULL = NULL
    PUBLIC endpoint AS Net.Endpoint OR NULL = NULL
    PUBLIC addrs AS Net.Addresses OR NULL = NULL
    PUBLIC STATIC sharedAddr AS Net.Address OR NULL = NULL
    PUBLIC STATIC sharedEndpoint AS Net.Endpoint OR NULL = NULL
    PUBLIC STATIC sharedAddrs AS Net.Addresses OR NULL = NULL

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION MustAddress(text AS STRING) AS Net.Address
    LET parsed AS Net.Address OR Error = Net.Address.Parse(text)
    IF parsed IS Error THEN
        STOP 1
    END IF
    RETURN parsed
END FUNCTION

FUNCTION MustEndpoint(text AS STRING, port AS UINT16) AS Net.Endpoint
    LET made AS Net.Endpoint OR Error = Net.Endpoint.Create(MustAddress(text), port)
    IF made IS Error THEN
        STOP 2
    END IF
    RETURN made
END FUNCTION

FUNCTION MustAddresses() AS Net.Addresses
    LET found AS Net.Addresses OR Error = Net.Resolve("localhost", 5000)
    IF found IS Error THEN
        STOP 3
    END IF
    RETURN found
END FUNCTION

FUNCTION EchoAddress(value AS Net.Address OR NULL) AS Net.Address OR NULL
    RETURN value
END FUNCTION

FUNCTION EchoEndpoint(value AS Net.Endpoint OR NULL) AS Net.Endpoint OR NULL
    RETURN value
END FUNCTION

FUNCTION EchoAddresses(value AS Net.Addresses OR NULL) AS Net.Addresses OR NULL
    RETURN value
END FUNCTION

FUNCTION Start() AS VOID
    LET optAddr AS Net.Address OR NULL = NULL
    LET optEp AS Net.Endpoint OR NULL = NULL
    LET optAddrs AS Net.Addresses OR NULL = NULL
    LET optCidr AS Net.CIDR OR NULL = NULL
    PRINT optAddr IS NULL, optEp IS NULL, optAddrs IS NULL, optCidr IS NULL
    PRINT optAddr, optEp, optAddrs

    optAddr = MustAddress("127.0.0.1")
    optEp = MustEndpoint("127.0.0.1", 8080)
    optAddrs = MustAddresses()
    LET parsedCidr AS Net.CIDR OR Error = Net.CIDR.Parse("10.0.0.0/8")
    IF parsedCidr IS Net.CIDR THEN
        optCidr = parsedCidr
    END IF
    PRINT optAddr IS Net.Address, optEp IS Net.Endpoint, optAddrs IS Net.Addresses, optCidr IS Net.CIDR
    PRINT optAddr, optEp, optAddrs

    IF optAddr IS Net.Address THEN
        PRINT optAddr.ToString()
    END IF
    IF optEp IS Net.Endpoint THEN
        PRINT optEp.Address().ToString(), optEp.Port()
    END IF
    IF optAddrs IS Net.Addresses THEN
        PRINT optAddrs.Count() > 0
    END IF
    IF optCidr IS Net.CIDR THEN
        PRINT optCidr.Network().ToString()
    END IF

    LET echoedAddr AS Net.Address OR NULL = EchoAddress(optAddr)
    LET echoedEp AS Net.Endpoint OR NULL = EchoEndpoint(optEp)
    LET echoedAddrs AS Net.Addresses OR NULL = EchoAddresses(optAddrs)
    IF echoedAddr IS Net.Address AND echoedEp IS Net.Endpoint AND echoedAddrs IS Net.Addresses THEN
        PRINT echoedAddr.ToString(), echoedEp.Port(), echoedAddrs.Count() > 0
    END IF

    LET box AS NetBox = NEW NetBox()
    box.addr = optAddr
    box.endpoint = optEp
    box.addrs = optAddrs
    NetBox.sharedAddr = optAddr
    NetBox.sharedEndpoint = optEp
    NetBox.sharedAddrs = optAddrs

    LET bAddr AS Net.Address OR NULL = box.addr
    LET bEp AS Net.Endpoint OR NULL = box.endpoint
    LET bAddrs AS Net.Addresses OR NULL = box.addrs
    IF bAddr IS Net.Address AND bEp IS Net.Endpoint AND bAddrs IS Net.Addresses THEN
        PRINT bAddr.ToString(), bEp.Port(), bAddrs.Count() > 0
    END IF

    LET rec AS NetRecord
    rec.addr = MustAddress("10.0.0.2")
    rec.endpoint = MustEndpoint("10.0.0.3", 9090)
    rec.addrs = MustAddresses()
    LET rAddr AS Net.Address OR NULL = rec.addr
    LET rEp AS Net.Endpoint OR NULL = rec.endpoint
    LET rAddrs AS Net.Addresses OR NULL = rec.addrs
    IF rAddr IS Net.Address AND rEp IS Net.Endpoint AND rAddrs IS Net.Addresses THEN
        PRINT rAddr.ToString(), rEp.Address().ToString(), rEp.Port(), rAddrs.Count() > 0
    END IF

    optAddr = NULL
    optEp = NULL
    optAddrs = NULL
    box.addr = NULL
    box.endpoint = NULL
    box.addrs = NULL
    NetBox.sharedAddr = NULL
    NetBox.sharedEndpoint = NULL
    NetBox.sharedAddrs = NULL
    PRINT optAddr IS NULL, optEp IS NULL, optAddrs IS NULL

    LET eps AS Net.Endpoint[2]
    eps[0] = MustEndpoint("10.0.1.1", 4000)
    eps[1] = MustEndpoint("10.0.1.2", 4001)
    PRINT eps[0].Address().ToString(), eps[0].Port(), eps[1].Address().ToString(), eps[1].Port()
    eps[0] = eps[1]
    PRINT eps[0].Address().ToString(), eps[0].Port()

    LET partial AS Net.Endpoint[2]
    partial[0] = MustEndpoint("10.0.1.3", 4002)
    PRINT partial[0].Address().ToString(), partial[0].Port()

    LET n AS INTEGER = 2
    LET dynEps AS Net.Endpoint[n]
    dynEps[0] = MustEndpoint("10.0.1.4", 4003)
    PRINT LEN(dynEps), dynEps[0].Address().ToString(), dynEps[0].Port()
END FUNCTION
"#;

const NET_OPTIONAL_AND_VECTOR_NO_RESOLVE: &str = r#"IMPORT HOST.Net AS Net

STRUCT NetRecord
    addr AS Net.Address OR NULL = NULL
    endpoint AS Net.Endpoint OR NULL = NULL
END STRUCT

CLASS NetBox
    PUBLIC addr AS Net.Address OR NULL = NULL
    PUBLIC endpoint AS Net.Endpoint OR NULL = NULL

    PUBLIC FUNCTION CONSTRUCTOR()
    END FUNCTION
END CLASS

FUNCTION MustAddress(text AS STRING) AS Net.Address
    LET parsed AS Net.Address OR Error = Net.Address.Parse(text)
    IF parsed IS Error THEN
        STOP 1
    END IF
    RETURN parsed
END FUNCTION

FUNCTION MustEndpoint(text AS STRING, port AS UINT16) AS Net.Endpoint
    LET made AS Net.Endpoint OR Error = Net.Endpoint.Create(MustAddress(text), port)
    IF made IS Error THEN
        STOP 2
    END IF
    RETURN made
END FUNCTION

FUNCTION Start() AS VOID
    LET box AS NetBox = NEW NetBox()
    LET rec AS NetRecord
    FOR i AS INTEGER = 1 TO 10
        LET optAddr AS Net.Address OR NULL = MustAddress("127.0.0.1")
        LET optEp AS Net.Endpoint OR NULL = MustEndpoint("10.0.0.1", 8080)
        box.addr = optAddr
        box.endpoint = optEp
        rec.addr = optAddr
        rec.endpoint = optEp
        LET eps AS Net.Endpoint[2]
        eps[0] = MustEndpoint("10.0.1.1", 4000)
        LET n AS INTEGER = 2
        LET dynEps AS Net.Endpoint[n]
        dynEps[0] = MustEndpoint("10.0.1.2", 4001)
    END FOR
    PRINT box.addr IS Net.Address, box.endpoint IS Net.Endpoint, rec.addr IS Net.Address, rec.endpoint IS Net.Endpoint
END FUNCTION
"#;

#[test]
fn net_optional_and_vector_compile_and_track_ownership() {
    let expected = "\
TRUE TRUE TRUE TRUE
NULL NULL NULL
TRUE TRUE TRUE TRUE
HOST.Net.Address HOST.Net.Endpoint HOST.Net.Addresses
127.0.0.1
127.0.0.1 8080
TRUE
10.0.0.0
127.0.0.1 8080 TRUE
127.0.0.1 8080 TRUE
10.0.0.2 10.0.0.3 9090 TRUE
TRUE TRUE TRUE
10.0.1.1 4000 10.0.1.2 4001
10.0.1.2 4001
10.0.1.3 4002
2 10.0.1.4 4003
";
    for (mode, output) in outputs("net-optional-and-vector", NET_OPTIONAL_AND_VECTOR) {
        assert_eq!(output, expected, "{mode}");
    }
    #[cfg(unix)]
    {
        use support::matrix::{Cell, leak_failures, sanitizer_failures};
        let asan = sanitizer_failures(
            &[Cell {
                name: "net-optional-and-vector".to_owned(),
                source: NET_OPTIONAL_AND_VECTOR.to_owned(),
                expected: expected.to_owned(),
            }],
            "net-optional-and-vector-asan",
        );
        assert!(asan.is_empty(), "{}", asan.join("\n"));
        let leaks = leak_failures(
            &[Cell {
                name: "net-optional-and-vector-leaks".to_owned(),
                source: NET_OPTIONAL_AND_VECTOR_NO_RESOLVE.to_owned(),
                expected: "TRUE TRUE TRUE TRUE\n".to_owned(),
            }],
            "net-optional-and-vector-lsan",
        );
        assert!(leaks.is_empty(), "{}", leaks.join("\n"));
    }
}

#[test]
fn endpoint_null_equality() {
    let program = r#"IMPORT HOST.Net AS Net

FUNCTION Start() AS VOID
    LET absent AS Net.Endpoint OR NULL = NULL
    PRINT absent = NULL, absent <> NULL, NULL = absent, NULL <> absent
    LET address AS Net.Address OR Error = Net.Address.Parse("10.0.0.1")
    IF address IS Error THEN STOP 1
    LET created AS Net.Endpoint OR Error = Net.Endpoint.Create(address, 80)
    IF created IS Error THEN STOP 2
    LET present AS Net.Endpoint OR NULL = created
    PRINT present = NULL, present <> NULL, NULL = present, NULL <> present
END FUNCTION
"#;
    for (mode, output) in outputs("net-endpoint-null-equality", program) {
        assert_eq!(
            output, "TRUE FALSE TRUE FALSE\nFALSE TRUE FALSE TRUE\n",
            "{mode}"
        );
    }
}

#[test]
fn default_endpoint_vector_slots() {
    let program = r"IMPORT HOST.Net AS Net

FUNCTION Start() AS VOID
    LET fixed AS Net.Endpoint[2]
    PRINT fixed[1].Port()
    PRINT fixed[1].Address().ToString()
    PRINT fixed[1].Address().IsIPv4(), fixed[1].Address().IsIPv6()
    LET n AS INTEGER = 2
    LET dynamic AS Net.Endpoint[n]
    PRINT dynamic[0].Port(), dynamic[1].Address().ToString()
    PRINT dynamic[1].Address().IsIPv4()
END FUNCTION
";
    for (mode, output) in outputs("net-default-endpoint-slots", program) {
        assert_eq!(
            output, "0\n0.0.0.0\nTRUE FALSE\n0 0.0.0.0\nTRUE\n",
            "{mode}"
        );
    }
}
