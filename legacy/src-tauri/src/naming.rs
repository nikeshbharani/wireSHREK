//! Human-friendly naming for IP endpoints.
//!
//! Turns bare addresses into something a person understands:
//!   * this machine's own IPs  -> "You"
//!   * private/LAN addresses   -> a reverse-DNS name, else a playful "Local ..."
//!   * loopback                -> "Loopback"
//!   * multicast/broadcast     -> "Multicast" / "Broadcast"
//!   * public addresses        -> reverse-DNS hostname when it resolves
//!
//! Reverse-DNS is slow and blocking, so results are cached and lookups happen
//! off the hot capture path (see `capture.rs`).

use crate::model::EndpointKind;
use once_cell::sync::Lazy;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

/// Addresses that belong to this host. Refreshed when a capture starts.
static LOCAL_IPS: Lazy<RwLock<HashSet<String>>> = Lazy::new(|| RwLock::new(HashSet::new()));

/// Cache of already-resolved reverse-DNS names (ip -> name or empty for miss).
static DNS_CACHE: Lazy<RwLock<HashMap<String, Option<String>>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

/// A stable, cute label for local devices we can't otherwise name. Chosen
/// deterministically from the address so the same device keeps the same name.
const LOCAL_NICKS: &[&str] = &[
    "Local Ogre",
    "Local Donkey",
    "Local Cat",
    "Local Gremlin",
    "Local Neighbour",
    "Local Goblin",
    "Local Sidekick",
    "Local Buddy",
];

/// Record which addresses are "ours" for the current session.
pub fn set_local_ips(ips: HashSet<String>) {
    *LOCAL_IPS.write() = ips;
}

/// Classify an address into a coarse [`EndpointKind`].
pub fn classify(ip: &IpAddr) -> EndpointKind {
    if is_local_ip(&ip.to_string()) {
        return EndpointKind::You;
    }
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() {
                EndpointKind::Loopback
            } else if v4.is_multicast() || v4.is_broadcast() {
                EndpointKind::Multicast
            } else if is_private_v4(v4) {
                EndpointKind::Local
            } else {
                EndpointKind::Remote
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                EndpointKind::Loopback
            } else if v6.is_multicast() {
                EndpointKind::Multicast
            } else if is_private_v6(v6) {
                EndpointKind::Local
            } else {
                EndpointKind::Remote
            }
        }
    }
}

/// Produce the best available display name for an address given its kind.
/// Uses the DNS cache only — never blocks. Call [`resolve_blocking`] elsewhere
/// to populate the cache.
pub fn name_for(ip: &IpAddr, kind: EndpointKind) -> Option<String> {
    match kind {
        EndpointKind::You => Some("You".to_string()),
        EndpointKind::Loopback => Some("Loopback".to_string()),
        EndpointKind::Multicast => Some("Multicast".to_string()),
        EndpointKind::Local => cached_dns(ip).or_else(|| Some(local_nick(ip))),
        EndpointKind::Remote => cached_dns(ip),
    }
}

/// Look up a name from the cache without touching the network.
fn cached_dns(ip: &IpAddr) -> Option<String> {
    DNS_CACHE.read().get(&ip.to_string()).cloned().flatten()
}

/// Blocking reverse-DNS resolution, safe to call from a worker thread. Stores
/// the outcome (hit or miss) in the cache and returns the name if found.
pub fn resolve_blocking(ip: IpAddr) -> Option<String> {
    let key = ip.to_string();
    if let Some(cached) = DNS_CACHE.read().get(&key) {
        return cached.clone();
    }
    let resolved = dns_lookup::lookup_addr(&ip).ok().filter(|h| h != &key);
    DNS_CACHE.write().insert(key, resolved.clone());
    resolved
}

/// True if the address is one of ours.
fn is_local_ip(ip: &str) -> bool {
    LOCAL_IPS.read().contains(ip)
}

/// Deterministic cute nickname for an un-resolvable local device.
fn local_nick(ip: &IpAddr) -> String {
    let sum: u32 = ip.to_string().bytes().map(|b| b as u32).sum();
    LOCAL_NICKS[(sum as usize) % LOCAL_NICKS.len()].to_string()
}

/// RFC1918 + CGNAT + link-local private IPv4 ranges.
fn is_private_v4(ip: &std::net::Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local() || {
        // 100.64.0.0/10 carrier-grade NAT.
        let o = ip.octets();
        o[0] == 100 && (o[1] & 0xC0) == 0x40
    }
}

/// Unique-local (fc00::/7) and link-local (fe80::/10) IPv6.
fn is_private_v6(ip: &std::net::Ipv6Addr) -> bool {
    let seg = ip.segments()[0];
    (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80
}
