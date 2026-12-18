//! Enumerate capturable network interfaces and classify them so the UI can
//! group by physical / virtual / VPN / loopback adapters.

use crate::model::{InterfaceInfo, InterfaceKind};
use std::collections::HashSet;

/// Return every interface libpcap can see, enriched with a coarse category.
pub fn list_interfaces() -> Result<Vec<InterfaceInfo>, String> {
    let devices = pcap::Device::list().map_err(|e| e.to_string())?;

    let mut out = Vec::with_capacity(devices.len());
    for dev in devices {
        let addresses: Vec<String> = dev
            .addresses
            .iter()
            .map(|a| a.addr.to_string())
            .collect();

        let flags = &dev.flags;
        let up = flags.is_up() && flags.is_running();
        let loopback = flags.is_loopback();
        let kind = classify(&dev.name, loopback);

        out.push(InterfaceInfo {
            name: dev.name.clone(),
            description: dev.desc.clone(),
            addresses,
            up,
            loopback,
            kind,
        });
    }

    // Show running, non-loopback devices first — they're what people want.
    out.sort_by(|a, b| {
        let rank = |i: &InterfaceInfo| match (i.up, i.loopback) {
            (true, false) => 0,
            (true, true) => 1,
            (false, _) => 2,
        };
        rank(a).cmp(&rank(b)).then(a.name.cmp(&b.name))
    });

    Ok(out)
}

/// Best-effort category from the OS device name. Names differ per platform, so
/// we match the common prefixes seen on macOS, Linux and Windows.
fn classify(name: &str, loopback: bool) -> InterfaceKind {
    if loopback {
        return InterfaceKind::Loopback;
    }
    let n = name.to_ascii_lowercase();

    // VPN / tunnel adapters.
    let vpn_markers = ["utun", "tun", "tap", "ppp", "wg", "ipsec", "gpd", "nordlynx"];
    if vpn_markers.iter().any(|m| n.contains(m)) {
        return InterfaceKind::Vpn;
    }

    // Virtual bridges, containers, VMs.
    let virtual_markers = ["vboxnet", "vmnet", "bridge", "docker", "veth", "vnic", "llw", "awdl", "gif", "stf"];
    if virtual_markers.iter().any(|m| n.contains(m)) {
        return InterfaceKind::Virtual;
    }

    // Physical NIC prefixes.
    let physical_markers = ["en", "eth", "wlan", "wl", "wi-fi", "ethernet"];
    if physical_markers.iter().any(|m| n.starts_with(m)) {
        return InterfaceKind::Physical;
    }

    InterfaceKind::Unknown
}

/// Collect this machine's own IP addresses across all interfaces. Used by the
/// naming layer to label an endpoint as "You".
pub fn local_addresses() -> HashSet<String> {
    let mut set = HashSet::new();
    if let Ok(devices) = pcap::Device::list() {
        for dev in devices {
            for a in dev.addresses {
                set.insert(a.addr.to_string());
            }
        }
    }
    set
}
