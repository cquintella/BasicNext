use super::{NeighborError, complete_ndp_line, complete_neighbor_line};
use std::net::Ipv6Addr;

/// The form of `ndp -an` on macOS 27, with documentation addresses.
const NDP_TABLE: &str = "\
Neighbor                                Linklayer Address  Netif Expire    St Flgs Prbs
2001:db8:59:50ca:cf9:c4c8:9f68:bc2      2:0:5e:0:53:1          en0 17h53m8s  S
fe80::1%lo0                             (incomplete)         lo0 permanent R
fe80::103f:f379:6158:a354%en0           (incomplete)         en0 expired   N
fe80::1cc2:c593:3974:6891%en0           02:00:5e:00:53:af    en0 3s        R
fe80::ea45:8bff:fe4a:8878%en0           2:0:5e:0:53:2        en0 16s       R  R
fe80::880:2bff:fe11:44ed%awdl0          (incomplete)       awdl0 permanent R
fe80::880:2bff:fe11:44ed%llw0           2:0:5e:0:53:3       llw0 permanent R
";

#[test]
fn neighbor_ndp_rows_are_complete_entries_only() {
    let present = |address: &str| {
        let address: Ipv6Addr = address.parse().expect("an IPv6 address");
        NDP_TABLE
            .lines()
            .any(|line| complete_ndp_line(line, address))
    };
    assert!(present("2001:db8:59:50ca:cf9:c4c8:9f68:bc2"), "global");
    assert!(
        present("2001:0DB8:59:50CA:0CF9:C4C8:9F68:0BC2"),
        "another spelling"
    );
    assert!(
        present("fe80::1cc2:c593:3974:6891"),
        "link-local, with its interface"
    );
    assert!(present("fe80::ea45:8bff:fe4a:8878"), "with a flag");
    assert!(
        present("fe80::880:2bff:fe11:44ed"),
        "complete on one interface of two"
    );
    assert!(!present("fe80::1"), "incomplete");
    assert!(
        !present("fe80::103f:f379:6158:a354"),
        "incomplete and expired"
    );
    assert!(
        !present("2001:db8:59:50ca:cf9:c4c8:9f68:bc"),
        "a prefix of an entry"
    );
    assert!(!present("::"), "the heading is no entry");
}

#[test]
fn parses_complete_arp_and_ndp_lines_only() {
    assert!(complete_neighbor_line(
        "? (192.0.2.1) at aa:bb:cc:dd:ee:ff on en0",
        "192.0.2.1"
    ));
    assert!(!complete_neighbor_line(
        "? (192.0.2.1) at (incomplete) on en0",
        "192.0.2.1"
    ));
    assert!(!complete_neighbor_line(
        "? (192.0.2.2) at aa:bb:cc:dd:ee:ff on en0",
        "192.0.2.1"
    ));
}

#[test]
fn resolve_trusted_program_rejects_untrusted_names_and_paths() {
    assert!(super::resolve_trusted_program("sh").is_none());
    assert!(super::resolve_trusted_program("evil").is_none());
    assert!(super::resolve_trusted_program("../arp").is_none());
    #[cfg(target_os = "macos")]
    {
        assert!(super::resolve_trusted_program("arp").is_some());
        assert!(super::resolve_trusted_program("ndp").is_some());
    }
}

/// This crate starts no program: the port gets the trusted path and the
/// arguments, and what it gives back decides the answer.
#[test]
fn neighbor_fd_isolation_the_table_program_starts_through_the_port() {
    let address: crate::Address = "fe80::ea45:8bff:fe4a:8878".parse().expect("address");
    let asked = std::cell::RefCell::new(Vec::new());
    let answer = |table: Option<&str>| {
        super::neighbor(address, &|program, arguments| {
            asked
                .borrow_mut()
                .push(format!("{program} {}", arguments.join(" ")));
            table.map(str::to_owned)
        })
    };
    let results = [answer(Some(NDP_TABLE)), answer(Some("")), answer(None)];
    if super::resolve_trusted_program("ndp").is_none() {
        assert!(asked.into_inner().is_empty(), "a host without the program");
        assert!(
            results
                .iter()
                .all(|found| matches!(found, Err(NeighborError::Unsupported)))
        );
        return;
    }
    assert!(matches!(results[0], Ok(found) if found == address));
    assert!(matches!(results[1], Err(NeighborError::NotFound)));
    assert!(matches!(results[2], Err(NeighborError::Unsupported)));
    assert_eq!(asked.into_inner(), ["/usr/sbin/ndp -an"; 3]);
}
