//! Everyday words for network things, and the colours that go with them.

use crate::engine::{FlowInfo, Place};
use eframe::egui::Color32;

pub struct Class {
    pub name: &'static str,
    pub color: Color32,
    pub plain: &'static str,
}

/// Families of traffic. The colours were checked together, in this order, for
/// colour-blind separation on the dark background.
pub const CLASSES: [Class; 6] = [
    Class { name: "Secure web", color: Color32::from_rgb(0x10, 0xa3, 0x7f), plain: "Websites and apps, locked so that only the two ends can read it." },
    Class { name: "Looking up names", color: Color32::from_rgb(0xc9, 0x85, 0x00), plain: "Asking the internet's phone book (DNS) where a name lives." },
    Class { name: "Calls and games", color: Color32::from_rgb(0x4b, 0x8e, 0xf2), plain: "Fast, live traffic (UDP): calls, games, some VPNs." },
    Class { name: "Housekeeping", color: Color32::from_rgb(0xe0, 0x55, 0x9a), plain: "Your computer keeping itself connected: setting the clock, finding devices nearby." },
    Class { name: "Other apps", color: Color32::from_rgb(0x8f, 0x74, 0xea), plain: "Mail, remote terminals, databases and the rest." },
    Class { name: "Not locked", color: Color32::from_rgb(0xdd, 0x5a, 0x33), plain: "Old-style web (HTTP). Anyone along the way could read it." },
];
pub const NOT_LOCKED: u8 = 5;

pub fn place(p: Place) -> &'static str {
    match p {
        Place::Internet => "On the internet",
        Place::Nearby => "On your local network",
        Place::Everyone => "Everyone on your local network",
        Place::ThisComputer => "On this computer",
        Place::Unknown => "Not known",
    }
}

/// What a protocol is for.
pub fn service(svc: &str) -> &'static str {
    match svc {
        "TLS" => "Locked web traffic",
        "QUIC" => "Locked web traffic, faster kind",
        "HTTP" => "Web traffic that is not locked",
        "DNS" => "Looking up a name",
        "DNS-TLS" => "Looking up a name, locked",
        "SSH" => "Remote terminal, locked",
        "Mail" => "Sending or fetching mail",
        "Postgres" | "MySQL" | "Redis" => "Talking to a database",
        "mDNS" | "LLMNR" | "SSDP" => "Finding devices nearby",
        "DHCP" => "Getting an address",
        "NTP" => "Setting the clock",
        "WireGuard" => "VPN tunnel, locked",
        "ICMP" => "Checking a connection",
        "ARP" => "Finding a device's hardware address",
        "IGMP" => "Joining a group broadcast",
        "UDP" => "Live data, such as calls or games",
        "Other" => "Counted, but not broken down",
        _ => "App data",
    }
}

/// One friendly sentence or two about a conversation.
pub fn about(f: &FlowInfo) -> String {
    if f.place == Place::Unknown {
        return "Calls, games and other live traffic that your system counts in total, but not app by app. Turn on packet capture to see inside.".into();
    }
    let lock = match (f.cls, f.svc) {
        (0, _) | (_, "SSH" | "WireGuard" | "DNS-TLS") => "It is locked: others can see that you two are talking, but not what is said.",
        (5, _) => "",
        (1, _) => "This is how a name like example.com becomes an address. These questions are usually not locked.",
        (3, _) => "This is normal background activity.",
        _ => "",
    };
    format!("{}. {lock}", service(f.svc)).trim_end().trim_end_matches(". ").to_string()
}

/// How far away a round trip feels.
pub fn distance(ms: f32) -> &'static str {
    match ms {
        m if m <= 0.0 => "distance unknown",
        m if m < 2.0 => "next door",
        m if m < 20.0 => "close by",
        m if m < 80.0 => "some way off",
        m if m < 180.0 => "far away",
        _ => "very far away",
    }
}

pub fn bytes(n: f64) -> String {
    if n < 1000.0 {
        return format!("{n:.0} B");
    }
    let (mut n, mut unit) = (n / 1000.0, "KB");
    for u in ["MB", "GB", "TB"] {
        if n < 999.5 {
            break;
        }
        (n, unit) = (n / 1000.0, u);
    }
    if n < 9.95 { format!("{n:.1} {unit}") } else { format!("{n:.0} {unit}") }
}
pub fn speed(n: f64) -> String {
    format!("{}/s", bytes(n))
}
pub fn millis(ms: f32) -> String {
    match ms {
        m if m <= 0.0 => String::new(),
        m if m < 10.0 => format!("{m:.1} ms"),
        m => format!("{m:.0} ms"),
    }
}

/// Local wall-clock time.
pub fn clock(ms: f64, fraction: bool) -> String {
    let secs = (ms / 1000.0).floor() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    let s = format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec);
    if fraction { format!("{s}.{:03}", ms.rem_euclid(1000.0) as u32) } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(bytes(999.0), "999 B");
        assert_eq!(bytes(1500.0), "1.5 KB");
        assert_eq!(bytes(999_700.0), "1.0 MB");
        assert_eq!(speed(25e6), "25 MB/s");
    }
}
