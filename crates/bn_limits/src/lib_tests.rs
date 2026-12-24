use super::{LIMITS_REGISTRY, dispatch_limits, net_limits, parse_registry};

#[test]
fn embedded_registry_has_accepted_defaults() {
    let net = net_limits();
    assert_eq!(net.socket_handles_max, 256);
    assert_eq!(net.resolved_addresses_max, 16);
    assert_eq!(net.datagram_max_bytes, 65_536);

    let dispatch = dispatch_limits();
    assert_eq!(dispatch.worker_count, 8);
    assert_eq!(dispatch.worker_count_max, 64);
    assert_eq!(dispatch.pending_tickets_max, 1_024);
    assert_eq!(dispatch.queue_threads_max, 256);
    assert_eq!(dispatch.timeout_max_ms, 60_000);
}

#[test]
fn registry_rejects_default_above_maximum() {
    let bad = LIMITS_REGISTRY.replace("worker_count_default = 8", "worker_count_default = 999");
    assert!(parse_registry(&bad).is_err());
}
