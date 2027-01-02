use super::policy::{POLICY_ALL, POLICY_CONSOLE, POLICY_NET, POLICY_OK, POLICY_VERSION};
use super::{bn_rt_net_addresses_count, bn_rt_net_addresses_free, bn_rt_net_resolve};
use super::{
    bn_rt_net_handle_close, bn_rt_net_udp_bind, bn_rt_net_udp_local_endpoint,
    bn_rt_net_udp_packet_copy_to, bn_rt_net_udp_packet_size, bn_rt_net_udp_packet_source,
    bn_rt_net_udp_packet_truncated, bn_rt_net_udp_receive_handle, bn_rt_net_udp_send_to,
};
use super::{
    bn_rt_net_tcp_accept, bn_rt_net_tcp_connect, bn_rt_net_tcp_listen_with_backlog,
    bn_rt_net_tcp_read, bn_rt_net_tcp_write,
};
use super::{monotonic_ns, timestamp_ms, timestamp_ms_from};
use std::io::{Read, Write};
use std::net::TcpStream as StdTcpStream;
use std::time::{Duration, UNIX_EPOCH};

#[test]

fn packed_string_index_preserves_ascii_and_multibyte_scalars() {
    let text = super::string::c_string_from_bytes("Aé界".as_bytes());
    for (index, expected) in ["A", "é", "界"].into_iter().enumerate() {
        let packed = super::string::bn_rt_str_index_utf8(
            text,
            i32::try_from(index).expect("small index"),
            std::ptr::null(),
        );
        let bytes = packed.to_ne_bytes();
        let nul = bytes.iter().position(|byte| *byte == 0).expect("NUL");
        assert_eq!(std::str::from_utf8(&bytes[..nul]), Ok(expected));
    }
    assert_eq!(super::string::bn_rt_str_release(text), 0);
}

#[test]
fn packed_char_uses_the_same_native_byte_contract_as_string_index() {
    let text = super::string::c_string_from_bytes("é".as_bytes());
    assert_eq!(
        super::string::bn_rt_str_char_utf8(i64::from(u32::from('é'))),
        super::string::bn_rt_str_index_utf8(text, 0, std::ptr::null())
    );
    assert_eq!(super::string::bn_rt_str_release(text), 0);
}

#[test]
fn console_c_abi_rechecks_execution_policy_at_call_boundary() {
    let _policy = super::policy::reset_for_tests();
    assert_eq!(
        super::bn_rt_policy_init(POLICY_VERSION, POLICY_ALL),
        POLICY_OK
    );
    super::policy::restrict_for_tests(POLICY_ALL & !(POLICY_CONSOLE | POLICY_NET));
    assert_eq!(super::bn_rt_console_beep(), 2);
    assert_eq!(super::bn_rt_net_addresses_count(std::ptr::null()), -2);
    assert_eq!(
        super::bn_rt_net_addresses_get(std::ptr::null(), 0, std::ptr::null_mut()),
        2
    );
}

#[test]
fn timestamp_before_epoch_is_negative() {
    assert_eq!(timestamp_ms_from(UNIX_EPOCH - Duration::from_millis(1)), -1);
}

#[test]
fn system_clocks_are_non_negative() {
    assert!(timestamp_ms() >= 0);
    let first = monotonic_ns();
    let second = monotonic_ns();
    assert!(first >= 0);
    assert!(second >= first);
}

#[test]
fn resolve_c_abi_returns_bounded_handle() {
    let _lock = super::network_test_lock();
    let host = super::c_string("localhost");
    let mut handle = std::ptr::null_mut();
    let status = bn_rt_net_resolve(host, 1_000, &raw mut handle);
    assert_eq!(status, 0);
    assert!(!handle.is_null());
    assert!((0..=64).contains(&bn_rt_net_addresses_count(handle)));
    bn_rt_net_addresses_free(handle);
    crate::string::bn_rt_str_release(host);
}

#[test]
fn udp_bind_c_abi_allocates_and_closes_handle() {
    let _lock = super::network_test_lock();
    let address = super::c_string("127.0.0.1");
    let mut handle = -1;
    assert_eq!(bn_rt_net_udp_bind(address, 0, &raw mut handle), 0);
    assert!(handle >= 0);
    assert_eq!(bn_rt_net_handle_close(handle), 0);
    // Close is idempotent (host-net.md): a second Close is not an error.
    assert_eq!(bn_rt_net_handle_close(handle), 0);
    crate::string::bn_rt_str_release(address);
}

#[test]
fn udp_local_endpoint_c_abi_returns_bound_port() {
    let _lock = super::network_test_lock();
    let address = super::c_string("127.0.0.1");
    let mut handle = -1;
    assert_eq!(bn_rt_net_udp_bind(address, 0, &raw mut handle), 0);
    let mut rendered = std::ptr::null_mut();
    let mut port = -1;
    assert_eq!(
        bn_rt_net_udp_local_endpoint(handle, &raw mut rendered, &raw mut port),
        0
    );
    assert!(!rendered.is_null());
    assert!(port > 0);
    assert_eq!(bn_rt_net_handle_close(handle), 0);
    crate::string::bn_rt_str_release(address);
}

#[test]
fn udp_receive_rejects_invalid_handle_and_bounds() {
    let _lock = super::network_test_lock();
    let mut packet = -1;
    assert_eq!(
        bn_rt_net_udp_receive_handle(-1, 65_507, 1_000, &raw mut packet),
        1
    );
    assert_eq!(packet, -1);
    assert_eq!(bn_rt_net_udp_packet_size(-1), -1);
}

#[test]
#[allow(unsafe_code)]
fn udp_c_abi_round_trip_preserves_payload_and_source() {
    let _lock = super::network_test_lock();
    let address = super::c_string("127.0.0.1");
    let mut sender = -1;
    let mut receiver = -1;
    assert_eq!(bn_rt_net_udp_bind(address, 0, &raw mut sender), 0);
    assert_eq!(bn_rt_net_udp_bind(address, 0, &raw mut receiver), 0);

    let mut receiver_address = std::ptr::null_mut();
    let mut receiver_port = -1;
    assert_eq!(
        bn_rt_net_udp_local_endpoint(receiver, &raw mut receiver_address, &raw mut receiver_port,),
        0
    );
    let payload = b"ping";
    let mut written = -1;
    assert_eq!(
        bn_rt_net_udp_send_to(
            sender,
            receiver_address.cast(),
            receiver_port,
            payload.as_ptr(),
            i32::try_from(payload.len()).expect("small payload"),
            &raw mut written,
        ),
        0
    );
    assert_eq!(written, 4);

    // The path `bnc` emits: a packet handle, then its members.
    let mut packet = -1;
    assert_eq!(
        bn_rt_net_udp_receive_handle(receiver, 1024, 1_000, &raw mut packet),
        0
    );
    assert_eq!(bn_rt_net_udp_packet_size(packet), 4);
    assert_eq!(bn_rt_net_udp_packet_truncated(packet), 0);
    let mut payload_out = [0u8; 8];
    let mut copied = -1;
    assert_eq!(
        bn_rt_net_udp_packet_copy_to(packet, payload_out.as_mut_ptr(), 8, &raw mut copied),
        0
    );
    assert_eq!(&payload_out[..4], payload);
    assert_eq!(copied, 4);
    let mut source = std::ptr::null_mut();
    let mut source_port = -1;
    assert_eq!(
        bn_rt_net_udp_packet_source(packet, &raw mut source, &raw mut source_port),
        0
    );
    assert!(source_port > 0);
    assert_eq!(bn_rt_net_handle_close(packet), 0);
    crate::string::bn_rt_str_release(receiver_address.cast());
    crate::string::bn_rt_str_release(source);
    assert_eq!(bn_rt_net_handle_close(sender), 0);
    assert_eq!(bn_rt_net_handle_close(receiver), 0);
    crate::string::bn_rt_str_release(address);
}

#[test]
#[allow(unsafe_code)]
fn tcp_c_abi_round_trip_preserves_payload() {
    let _lock = super::network_test_lock();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind listener");
    let port = listener.local_addr().expect("listener address").port();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept client");
        let mut input = [0u8; 4];
        stream.read_exact(&mut input).expect("read request");
        assert_eq!(&input, b"ping");
        stream.write_all(b"pong").expect("write response");
    });
    let address = super::c_string("127.0.0.1");
    let mut handle = -1;
    assert_eq!(
        bn_rt_net_tcp_connect(address, i32::from(port), 1_000, &raw mut handle),
        0
    );
    let mut written = -1;
    assert_eq!(
        bn_rt_net_tcp_write(handle, b"ping".as_ptr(), 4, &raw mut written),
        0
    );
    assert_eq!(written, 4);
    let mut output = [0u8; 4];
    let mut read = -1;
    assert_eq!(
        bn_rt_net_tcp_read(handle, output.as_mut_ptr(), 4, &raw mut read),
        0
    );
    assert_eq!(read, 4);
    assert_eq!(&output, b"pong");
    assert_eq!(bn_rt_net_handle_close(handle), 0);
    crate::string::bn_rt_str_release(address);
    worker.join().expect("worker completed");
}

#[test]
#[allow(unsafe_code)]
fn tcp_listener_c_abi_accepts_connection() {
    let _lock = super::network_test_lock();
    let address = super::c_string("127.0.0.1");
    let mut listener = -1;
    assert_eq!(
        bn_rt_net_tcp_listen_with_backlog(address, 0, 8, &raw mut listener),
        0
    );
    let mut rendered = std::ptr::null_mut();
    let mut port = -1;
    assert_eq!(
        super::bn_rt_net_tcp_listener_local_endpoint(listener, &raw mut rendered, &raw mut port),
        0
    );
    let worker = std::thread::spawn(move || {
        StdTcpStream::connect(("127.0.0.1", u16::try_from(port).expect("valid port")))
            .expect("connect listener")
    });
    let mut accepted = -1;
    assert_eq!(bn_rt_net_tcp_accept(listener, 1_000, &raw mut accepted), 0);
    assert!(accepted >= 0);
    worker.join().expect("client thread");
    crate::string::bn_rt_str_release(rendered.cast());
    assert_eq!(bn_rt_net_handle_close(accepted), 0);
    assert_eq!(bn_rt_net_handle_close(listener), 0);
    crate::string::bn_rt_str_release(address);
}

#[test]
#[allow(unsafe_code)]
fn tcp_read_c_abi_reports_eof_as_zero_bytes() {
    let _lock = super::network_test_lock();
    let address = super::c_string("127.0.0.1");
    let mut listener = -1;
    assert_eq!(
        bn_rt_net_tcp_listen_with_backlog(address, 0, 8, &raw mut listener),
        0
    );
    let mut rendered = std::ptr::null_mut();
    let mut port = -1;
    assert_eq!(
        super::bn_rt_net_tcp_listener_local_endpoint(listener, &raw mut rendered, &raw mut port),
        0
    );
    let worker = std::thread::spawn(move || {
        let stream = StdTcpStream::connect(("127.0.0.1", u16::try_from(port).expect("valid port")))
            .expect("connect listener");
        stream
            .shutdown(std::net::Shutdown::Both)
            .expect("shutdown client");
    });
    let mut accepted = -1;
    assert_eq!(bn_rt_net_tcp_accept(listener, 1_000, &raw mut accepted), 0);
    worker.join().expect("client");
    let mut buffer = [0_u8; 1];
    let mut read = -1;
    assert_eq!(
        bn_rt_net_tcp_read(accepted, buffer.as_mut_ptr(), 1, &raw mut read),
        0
    );
    assert_eq!(read, 0);
    crate::string::bn_rt_str_release(rendered.cast());
    assert_eq!(bn_rt_net_handle_close(accepted), 0);
    assert_eq!(bn_rt_net_handle_close(listener), 0);
    crate::string::bn_rt_str_release(address);
}

#[test]
fn clock_functions_respect_policy_clock() {
    let _policy = super::policy::reset_for_tests();
    assert!(super::bn_rt_clock_now() > 0);
    assert!(super::bn_rt_clock_timer() >= 0);

    // Restrict policy to exclude POLICY_CLOCK
    super::policy::restrict_for_tests(super::policy::POLICY_CONSOLE);
    assert_eq!(super::bn_rt_clock_now(), -1);
    assert_eq!(super::bn_rt_clock_timer(), -1);
}

/// A network test runs under an unrestricted policy that no policy test can
/// narrow while it holds the network lock (a restriction raced the TCP read).
#[test]
fn network_test_lock_keeps_policy_tests_out() {
    const HOLD: Duration = Duration::from_millis(200);
    let network = super::network_test_lock();
    let (restricted, observed) = std::sync::mpsc::channel();
    let policy_test = std::thread::spawn(move || {
        let _policy = super::policy::reset_for_tests();
        super::policy::restrict_for_tests(0);
        let _ = restricted.send(());
    });
    assert!(
        observed.recv_timeout(HOLD).is_err(),
        "a policy test restricted the policy under the network lock"
    );
    assert!(super::policy::allows(POLICY_NET));
    drop(network);
    policy_test.join().expect("policy test");
}

/// The first count stays; a refusal and a count past `INTEGER` are not kept.
#[test]
fn num_procs_keeps_the_first_count_and_no_failure() {
    let first = std::sync::OnceLock::new();
    let answer = |count: usize| std::num::NonZeroUsize::new(count).expect("not zero");
    let refused =
        super::first_processor_count(&first, || Err(std::io::ErrorKind::Unsupported.into()));
    let (message, cause) = refused.expect_err("the system refused");
    assert!(message.ends_with(&cause) && !cause.is_empty(), "{message}");
    let many = super::first_processor_count(&first, || Ok(answer(usize::MAX)));
    assert_eq!(many.expect_err("too many").1, "integer overflow");
    assert_eq!(
        super::first_processor_count(&first, || Ok(answer(6))),
        Ok(6)
    );
    let later = super::first_processor_count(&first, || panic!("asked again"));
    assert_eq!(later, Ok(6));
}
