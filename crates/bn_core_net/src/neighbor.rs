//! Read-only ARP/NDP neighbor lookup for HOST.Net.Neighbor.

use super::Address;
use std::net::{IpAddr, Ipv6Addr};
use std::process::Command;

#[derive(Debug)]
pub enum NeighborError {
    Unsupported,
    NotFound,
}

impl NeighborError {
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Unsupported => "direct-neighbor lookup unsupported on this host".into(),
            Self::NotFound => "direct-neighbor entry not found".into(),
        }
    }
}

/// Looks up an existing OS ARP/NDP entry for `address` without mutating it.
///
/// # Errors
///
/// Returns `NotFound` when the platform table has no complete entry. The
/// returned address is the queried address; the language API exposes address
/// identity, not the link-layer address.
pub fn neighbor(address: Address) -> Result<Address, NeighborError> {
    let ip = address.as_std();
    if ip.is_loopback() {
        return Ok(address);
    }
    let present = match ip {
        IpAddr::V4(ip) => arp_entry_present(&ip.to_string()),
        IpAddr::V6(ip) => ndp_entry_present(ip),
    };
    if present {
        Ok(address)
    } else {
        Err(NeighborError::NotFound)
    }
}

fn arp_entry_present(address: &str) -> bool {
    #[cfg(target_os = "linux")]
    if let Ok(table) = std::fs::read_to_string("/proc/net/arp") {
        return table.lines().skip(1).any(|line| {
            let mut fields = line.split_whitespace();
            fields.next() == Some(address)
                && fields.nth(2).is_some_and(|mac| mac != "00:00:00:00:00:00")
        });
    }

    command_entry_present("arp", &["-n", address], |line| {
        complete_neighbor_line(line, address)
    })
}

fn ndp_entry_present(address: Ipv6Addr) -> bool {
    command_entry_present("ndp", &["-an"], |line| complete_ndp_line(line, address))
}

fn resolve_trusted_program(program: &str) -> Option<&'static str> {
    const TRUSTED_PATHS: &[&str] = &[
        "/usr/sbin/arp",
        "/usr/bin/arp",
        "/sbin/arp",
        "/usr/sbin/ndp",
        "/usr/bin/ndp",
    ];
    TRUSTED_PATHS
        .iter()
        .copied()
        .find(|path| path.ends_with(&format!("/{program}")) && std::path::Path::new(path).exists())
}

fn command_entry_present(
    program: &str,
    arguments: &[&str],
    complete: impl Fn(&str) -> bool,
) -> bool {
    let Some(binary_path) = resolve_trusted_program(program) else {
        return false;
    };
    let Ok(output) = Command::new(binary_path).args(arguments).output() else {
        return false;
    };
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(complete)
}

/// A row of `ndp -an`: the address, with `%interface` when it is link-local, then
/// the link-layer address or `(incomplete)`.
fn complete_ndp_line(line: &str, address: Ipv6Addr) -> bool {
    let mut fields = line.split_whitespace();
    let (Some(neighbor), Some(link_layer)) = (fields.next(), fields.next()) else {
        return false;
    };
    let neighbor = neighbor.split('%').next().unwrap_or(neighbor);
    neighbor.parse() == Ok(address) && link_layer != "(incomplete)"
}

fn complete_neighbor_line(line: &str, address: &str) -> bool {
    let normalized = line.to_ascii_lowercase();
    normalized.contains(&format!("({address})").to_ascii_lowercase())
        && normalized.contains(" at ")
        && !normalized.contains("incomplete")
        && !normalized.contains("(incomplete)")
}

#[cfg(test)]
#[path = "neighbor_tests.rs"]
mod tests;
