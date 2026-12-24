use super::{Handle, insert, remove, with};
use crate::net::{Address, Endpoint, UdpSocket};

fn loopback_socket() -> UdpSocket {
    UdpSocket::bind(Endpoint::new(
        Address::parse("127.0.0.1").expect("loopback"),
        0,
    ))
    .expect("bind loopback")
}

#[test]
fn a_closed_handle_never_reaches_the_socket_that_reuses_its_slot() {
    let _lock = crate::network_test_lock();
    let first = insert(Handle::UdpSocket(loopback_socket())).expect("insert handle");
    assert!(with(first, |_| ()).expect("lookup").is_some());
    assert!(remove(first).expect("close").is_some());
    let second = insert(Handle::UdpSocket(loopback_socket())).expect("insert again");
    assert_ne!(first, second, "a reused slot gets a new generation");
    assert!(with(first, |_| ()).expect("lookup stale").is_none());
    assert!(with(second, |_| ()).expect("lookup live").is_some());
    assert!(remove(first).expect("stale close").is_none());
    assert!(with(second, |_| ()).expect("still live").is_some());
    let _ = remove(second);
}

#[test]
fn a_handle_cannot_be_accessed_or_closed_across_task_copies() {
    let _lock = crate::network_test_lock();
    let first = bn_copy_abi::run(|| {
        insert(Handle::UdpSocket(loopback_socket())).expect("insert in first task")
    });
    bn_copy_abi::run(|| {
        let second = insert(Handle::UdpSocket(loopback_socket())).expect("insert in second task");
        assert_ne!(
            first, second,
            "handles in different task copies must have different tags"
        );
        assert!(
            with(first, |_| ()).expect("lookup cross-task").is_none(),
            "cross-task lookup must yield None"
        );
        assert!(
            remove(first).expect("close cross-task").is_none(),
            "cross-task close must yield None"
        );
        assert!(
            with(second, |_| ()).expect("lookup current").is_some(),
            "current task handle must still be live"
        );
        let _ = remove(second);
    });
}

#[test]
fn udp_packets_do_not_exhaust_socket_quota() {
    let _lock = crate::network_test_lock();
    let max = bn_limits::net_limits().socket_handles_max;
    let endpoint = Endpoint::new(Address::parse("127.0.0.1").expect("loopback"), 0);
    let mut packets = Vec::new();
    // Insert more packets than socket_handles_max into the handle table.
    for _ in 0..(max + 10) {
        let packet = crate::net::UdpPacket::new(endpoint, vec![1, 2, 3], false);
        let handle =
            insert(Handle::UdpPacket(super::HeldPacket::new(packet))).expect("insert packet");
        packets.push(handle);
    }
    for handle in packets {
        assert!(with(handle, |_| ()).expect("lookup packet").is_some());
        assert!(remove(handle).expect("close packet").is_some());
    }
}
