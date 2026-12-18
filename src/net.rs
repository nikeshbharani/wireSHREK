//! Network interfaces, under names people recognise.

use std::collections::HashMap;
use std::net::IpAddr;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum IfKind {
    Wifi,
    Wired,
    Vpn,
    Virtual,
    Loopback,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Iface {
    /// What the system calls it, such as `wlan0` or `en0`.
    pub dev: String,
    /// What people call it, such as "Wi-Fi".
    pub label: String,
    pub kind: IfKind,
}

impl Iface {
    pub fn new(dev: &str) -> Self {
        let kind = classify(dev);
        let label = match kind {
            IfKind::Wifi => "Wi-Fi",
            IfKind::Wired => "Wired network",
            IfKind::Vpn => "VPN",
            IfKind::Virtual => "Virtual network",
            IfKind::Loopback => "Inside this computer",
            IfKind::Other => dev,
        };
        Iface { dev: dev.into(), label: label.into(), kind }
    }

    pub fn about(&self) -> &'static str {
        match self.kind {
            IfKind::Wifi => "Your wireless connection to the router.",
            IfKind::Wired => "Your cable connection to the network.",
            IfKind::Vpn => "A private tunnel. Traffic here is wrapped up and sent on through your normal connection.",
            IfKind::Virtual => "Used by containers and virtual machines on this computer.",
            IfKind::Loopback => "Programs on this computer talking to each other. It never leaves the machine.",
            IfKind::Other => "A network connection on this computer.",
        }
    }
}

#[cfg(target_os = "macos")]
fn wifi_devices() -> &'static std::collections::HashSet<String> {
    static W: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    W.get_or_init(|| {
        let out = std::process::Command::new("/usr/sbin/networksetup")
            .arg("-listallhardwareports")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        wifi_from_ports(&out)
    })
}

/// Devices listed under a Wi-Fi heading by `networksetup -listallhardwareports`.
#[cfg(any(target_os = "macos", test))]
fn wifi_from_ports(text: &str) -> std::collections::HashSet<String> {
    let (mut wifi, mut out) = (false, std::collections::HashSet::new());
    for l in text.lines() {
        if let Some(p) = l.strip_prefix("Hardware Port: ") {
            wifi = p.contains("Wi-Fi") || p.contains("AirPort");
        } else if let Some(d) = l.strip_prefix("Device: ").filter(|_| wifi) {
            out.insert(d.trim().into());
        }
    }
    out
}

fn classify(dev: &str) -> IfKind {
    #[cfg(target_os = "macos")]
    let wifi = wifi_devices().contains(dev);
    #[cfg(not(target_os = "macos"))]
    let wifi = dev.starts_with("wl") || std::path::Path::new("/sys/class/net").join(dev).join("wireless").exists();
    let has = |l: &[&str]| l.iter().any(|p| dev.starts_with(p));
    if wifi {
        IfKind::Wifi
    } else if dev == "lo" || dev == "lo0" {
        IfKind::Loopback
    } else if has(&["utun", "tun", "tap", "wg", "ppp", "ipsec", "tailscale", "nordlynx", "proton"]) {
        IfKind::Vpn
    } else if has(&["docker", "veth", "br-", "virbr", "vmnet", "bridge", "vbox", "podman", "lxc", "lxd"]) {
        IfKind::Virtual
    } else if has(&["en", "eth"]) {
        IfKind::Wired
    } else {
        IfKind::Other
    }
}

/// Interfaces worth watching. Leaves out ones that only mirror others' traffic.
pub fn watchable() -> Vec<String> {
    pcap::Device::list()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.flags.is_up() && !d.addresses.is_empty())
        .map(|d| d.name)
        .filter(|n| {
            let skip = ["any", "nflog", "nfqueue", "dbus", "bluetooth", "usbmon", "veth", "awdl", "llw", "ap1", "gif", "stf", "anpi", "pktap", "iptap"];
            !skip.iter().any(|p| n.starts_with(p))
        })
        .collect()
}

/// The router: where traffic for the internet is handed over.
pub fn gateway() -> Option<IpAddr> {
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("/sbin/route").args(["-n", "get", "default"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        return text.lines().find_map(|l| l.trim().strip_prefix("gateway: ")?.parse().ok());
    }
    let text = std::fs::read_to_string("/proc/net/route").ok()?;
    text.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        let g = u32::from_str_radix(f.get(2)?, 16).ok()?;
        (f[1] == "00000000" && g != 0).then(|| std::net::Ipv4Addr::from(g.to_ne_bytes()).into())
    })
}

/// Which interface owns each of this computer's addresses.
pub fn addresses() -> HashMap<IpAddr, String> {
    let mut m = HashMap::new();
    for d in pcap::Device::list().unwrap_or_default() {
        for a in d.addresses {
            m.insert(a.addr, d.name.clone());
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (d, k) in [("wlan0", IfKind::Wifi), ("enp0s5", IfKind::Wired), ("utun4", IfKind::Vpn), ("wg0", IfKind::Vpn), ("br-12ab", IfKind::Virtual), ("lo", IfKind::Loopback)] {
            assert_eq!(classify(d), k, "{d}");
        }
        let t = "Hardware Port: Ethernet\nDevice: en5\n\nHardware Port: Wi-Fi\nDevice: en0\nEthernet Address: aa\n";
        assert_eq!(wifi_from_ports(t), ["en0".to_string()].into());
    }
}
