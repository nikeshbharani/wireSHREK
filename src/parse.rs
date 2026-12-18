//! Packet parsing. `parse` is the cheap hot-path pass run on every packet;
//! `layers` is the detailed pass run only when someone inspects one.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const TCP: u8 = 6;
pub const UDP: u8 = 17;
pub const ICMP: u8 = 1;
pub const ICMP6: u8 = 58;
/// Not an IP protocol number; a private marker for ARP frames.
pub const ARP: u8 = 254;

pub struct Parsed<'a> {
    pub src: IpAddr,
    pub dst: IpAddr,
    pub sp: u16,
    pub dp: u16,
    pub proto: u8,
    pub flags: u8,
    pub seq: u32,
    pub payload: &'a [u8],
}

fn be16(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(o)?, *d.get(o + 1)?]))
}
fn be32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?))
}
fn ip4(d: &[u8], o: usize) -> Option<IpAddr> {
    let b: [u8; 4] = d.get(o..o + 4)?.try_into().ok()?;
    Some(Ipv4Addr::from(b).into())
}
fn ip6(d: &[u8], o: usize) -> Option<IpAddr> {
    let b: [u8; 16] = d.get(o..o + 16)?.try_into().ok()?;
    Some(Ipv6Addr::from(b).into())
}

/// Returns (ethertype, offset of the network layer) for a pcap link type.
fn link(linktype: i32, d: &[u8]) -> Option<(u16, usize)> {
    let by_version = |o: usize| match d.get(o)? >> 4 {
        4 => Some((0x0800, o)),
        6 => Some((0x86dd, o)),
        _ => None,
    };
    match linktype {
        1 => {
            let (mut et, mut o) = (be16(d, 12)?, 14);
            while matches!(et, 0x8100 | 0x88a8) {
                et = be16(d, o + 2)?;
                o += 4;
            }
            Some((et, o))
        }
        0 | 108 => by_version(4),
        12 | 14 | 101 | 228 | 229 => by_version(0),
        113 => Some((be16(d, 14)?, 16)),
        276 => Some((be16(d, 0)?, 20)),
        _ => None,
    }
}

struct Net {
    src: IpAddr,
    dst: IpAddr,
    proto: u8,
    /// Transport offset, and the end of the IP datagram (excludes padding).
    off: usize,
    end: usize,
    /// False for non-first fragments, which carry no transport header.
    first: bool,
}

fn network(et: u16, o: usize, d: &[u8]) -> Option<Net> {
    match et {
        0x0800 => {
            let ihl = ((d.get(o)? & 15) as usize) * 4;
            if ihl < 20 {
                return None;
            }
            let total = be16(d, o + 2)? as usize;
            // Offloaded packets can report a total length of zero.
            let end = if total < ihl { d.len() } else { (o + total).min(d.len()) };
            Some(Net {
                src: ip4(d, o + 12)?,
                dst: ip4(d, o + 16)?,
                proto: *d.get(o + 9)?,
                off: o + ihl,
                end,
                first: be16(d, o + 6)? & 0x1fff == 0,
            })
        }
        0x86dd => {
            let plen = be16(d, o + 4)? as usize;
            let end = if plen == 0 { d.len() } else { (o + 40 + plen).min(d.len()) };
            let (mut proto, mut off, mut first) = (*d.get(o + 6)?, o + 40, true);
            while matches!(proto, 0 | 43 | 44 | 60) {
                let next = *d.get(off)?;
                if proto == 44 {
                    first = be16(d, off + 2)? & 0xfff8 == 0;
                    off += 8;
                } else {
                    off += (*d.get(off + 1)? as usize + 1) * 8;
                }
                proto = next;
                if !first {
                    break;
                }
            }
            Some(Net { src: ip6(d, o + 8)?, dst: ip6(d, o + 24)?, proto, off, end, first })
        }
        0x0806 => Some(Net {
            src: ip4(d, o + 14)?,
            dst: ip4(d, o + 24)?,
            proto: ARP,
            off: o,
            end: d.len(),
            first: false,
        }),
        _ => None,
    }
}

pub fn parse(linktype: i32, d: &[u8]) -> Option<Parsed<'_>> {
    let (et, o) = link(linktype, d)?;
    let n = network(et, o, d)?;
    let mut p = Parsed {
        src: n.src, dst: n.dst, sp: 0, dp: 0, proto: n.proto, flags: 0, seq: 0, payload: &[],
    };
    if !n.first {
        return Some(p);
    }
    let t = d.get(n.off..n.end).unwrap_or(&[]);
    match n.proto {
        TCP if t.len() >= 20 => {
            p.sp = be16(t, 0)?;
            p.dp = be16(t, 2)?;
            p.seq = be32(t, 4)?;
            p.flags = t[13];
            p.payload = t.get((t[12] >> 4) as usize * 4..).unwrap_or(&[]);
        }
        UDP if t.len() >= 8 => {
            p.sp = be16(t, 0)?;
            p.dp = be16(t, 2)?;
            p.payload = &t[8..];
        }
        _ => p.payload = t,
    }
    Some(p)
}

// ---- Service identification ------------------------------------------------

/// Traffic families; the indices match `words::CLASSES`.
pub const SECURE: u8 = 0;
pub const LOOKUP: u8 = 1;
pub const DATAGRAM: u8 = 2;
pub const HOUSE: u8 = 3;
pub const STREAM: u8 = 4;
pub const PLAIN: u8 = 5;

fn looks_http(p: &[u8]) -> bool {
    [&b"GET "[..], b"POST ", b"PUT ", b"HEAD ", b"DELETE ", b"OPTIONS ", b"PATCH ", b"HTTP/1."]
        .iter()
        .any(|m| p.starts_with(m))
}

/// What the traffic is, from its payload where that is telling, else its ports.
pub fn service(proto: u8, a: u16, b: u16, payload: &[u8]) -> (&'static str, u8) {
    let port = |p: u16| a == p || b == p;
    match proto {
        TCP => {
            if payload.len() > 2 && (0x14..=0x17).contains(&payload[0]) && payload[1] == 3 {
                return ("TLS", SECURE);
            }
            if looks_http(payload) {
                return ("HTTP", PLAIN);
            }
            if port(443) || port(8443) {
                ("TLS", SECURE)
            } else if port(80) {
                ("HTTP", PLAIN)
            } else if port(53) {
                ("DNS", LOOKUP)
            } else if port(853) {
                ("DNS-TLS", LOOKUP)
            } else if port(22) {
                ("SSH", STREAM)
            } else if port(993) || port(995) || port(465) || port(587) {
                ("Mail", STREAM)
            } else if port(5432) {
                ("Postgres", STREAM)
            } else if port(3306) {
                ("MySQL", STREAM)
            } else if port(6379) {
                ("Redis", STREAM)
            } else {
                ("TCP", STREAM)
            }
        }
        UDP => {
            if port(443) {
                ("QUIC", SECURE)
            } else if port(53) {
                ("DNS", LOOKUP)
            } else if port(5353) {
                ("mDNS", HOUSE)
            } else if port(5355) {
                ("LLMNR", HOUSE)
            } else if port(1900) {
                ("SSDP", HOUSE)
            } else if port(67) || port(68) || port(546) || port(547) {
                ("DHCP", HOUSE)
            } else if port(123) {
                ("NTP", HOUSE)
            } else if port(51820) {
                ("WireGuard", DATAGRAM)
            } else {
                ("UDP", DATAGRAM)
            }
        }
        ICMP | ICMP6 => ("ICMP", HOUSE),
        ARP => ("ARP", HOUSE),
        2 => ("IGMP", HOUSE),
        _ => ("IP", HOUSE),
    }
}

// ---- DNS -------------------------------------------------------------------

fn dns_name(d: &[u8], mut o: usize) -> Option<(String, usize)> {
    let (mut name, mut end, mut hops) = (String::new(), None, 0);
    loop {
        let l = *d.get(o)? as usize;
        if l & 0xc0 == 0xc0 {
            end.get_or_insert(o + 2);
            o = (l & 0x3f) << 8 | *d.get(o + 1)? as usize;
            hops += 1;
            if hops > 16 {
                return None;
            }
        } else if l == 0 {
            return Some((name, end.unwrap_or(o + 1)));
        } else {
            if !name.is_empty() {
                name.push('.');
            }
            for &c in d.get(o + 1..o + 1 + l)? {
                name.push(if c.is_ascii_graphic() { c as char } else { '?' });
            }
            if name.len() > 255 {
                return None;
            }
            o += 1 + l;
        }
    }
}

pub struct Dns {
    pub response: bool,
    pub question: String,
    pub qtype: u16,
    pub rcode: u8,
    pub addrs: Vec<IpAddr>,
}

pub fn dns(d: &[u8]) -> Option<Dns> {
    let (flags, qd, an) = (be16(d, 2)?, be16(d, 4)?, be16(d, 6)?);
    let (mut question, mut qtype, mut o) = (String::new(), 0, 12);
    for i in 0..qd.min(8) {
        let (n, e) = dns_name(d, o)?;
        if i == 0 {
            question = n;
            qtype = be16(d, e)?;
        }
        o = e + 4;
    }
    let mut addrs = vec![];
    for _ in 0..an.min(64) {
        let Some((_, e)) = dns_name(d, o) else { break };
        let (Some(ty), Some(len)) = (be16(d, e), be16(d, e + 8)) else { break };
        let a = match (ty, len) {
            (1, 4) => ip4(d, e + 10),
            (28, 16) => ip6(d, e + 10),
            _ => None,
        };
        addrs.extend(a);
        o = e + 10 + len as usize;
    }
    Some(Dns { response: flags & 0x8000 != 0, question, qtype, rcode: (flags & 15) as u8, addrs })
}

fn qtype_name(t: u16) -> String {
    match t {
        1 => "A".into(),
        5 => "CNAME".into(),
        12 => "PTR".into(),
        15 => "MX".into(),
        16 => "TXT".into(),
        28 => "AAAA".into(),
        33 => "SRV".into(),
        65 => "HTTPS".into(),
        _ => format!("type {t}"),
    }
}

// ---- TLS / HTTP host names ---------------------------------------------------

pub fn is_client_hello(p: &[u8]) -> bool {
    p.len() > 5 && p[0] == 0x16 && p[1] == 3 && p[5] == 1
}

/// Server name from a (possibly truncated) TLS ClientHello.
pub fn sni(p: &[u8]) -> Option<String> {
    if !is_client_hello(p) {
        return None;
    }
    let mut o = 5 + 4 + 2 + 32;
    o += 1 + *p.get(o)? as usize;
    o += 2 + be16(p, o)? as usize;
    o += 1 + *p.get(o)? as usize;
    o += 2;
    loop {
        let (ty, len) = (be16(p, o)?, be16(p, o + 2)? as usize);
        if ty == 0 {
            let n = be16(p, o + 7)? as usize;
            let s = std::str::from_utf8(p.get(o + 9..o + 9 + n)?).ok()?;
            return valid_host(s);
        }
        o += 4 + len;
    }
}

pub fn http_host(p: &[u8]) -> Option<String> {
    if !looks_http(p) || p.starts_with(b"HTTP/") {
        return None;
    }
    let head = String::from_utf8_lossy(&p[..p.len().min(2048)]);
    let line = head.lines().skip(1).find(|l| l.to_ascii_lowercase().starts_with("host:"))?;
    valid_host(line[5..].trim().split(':').next()?)
}

fn valid_host(s: &str) -> Option<String> {
    let ok = !s.is_empty()
        && s.len() < 254
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c));
    ok.then(|| s.to_ascii_lowercase())
}

// ---- Human-readable output ----------------------------------------------------

pub fn flag_names(f: u8) -> String {
    [(2, "SYN"), (1, "FIN"), (4, "RST"), (8, "PSH"), (16, "ACK"), (32, "URG")]
        .iter()
        .filter(|(b, _)| f & b != 0)
        .map(|(_, n)| *n)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn info(p: &Parsed, svc: &str) -> String {
    if matches!(svc, "DNS" | "mDNS" | "LLMNR") && p.proto == UDP {
        if let Some(d) = dns(p.payload) {
            let q = format!("{} {}", qtype_name(d.qtype), d.question);
            return match (d.response, d.rcode) {
                (false, _) => format!("Where is {q}?"),
                (true, 3) => format!("{q}: no such name"),
                (true, _) if d.addrs.is_empty() => format!("Answer for {q}"),
                (true, _) => format!(
                    "{} is {}",
                    d.question,
                    d.addrs.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(", ")
                ),
            };
        }
    }
    if svc == "HTTP" && looks_http(p.payload) {
        let l = p.payload.split(|&c| c == b'\r').next().unwrap_or(&[]);
        return String::from_utf8_lossy(&l[..l.len().min(120)]).into();
    }
    if svc == "TLS" {
        if let Some(h) = sni(p.payload) {
            return format!("Opening secure connection to {h}");
        }
        match p.payload.first() {
            Some(0x16) => return "TLS handshake".into(),
            Some(0x17) => return format!("Encrypted data, {} bytes", p.payload.len()),
            Some(0x15) => return "TLS alert".into(),
            _ => {}
        }
    }
    match p.proto {
        TCP if p.flags & 0x12 == 2 => "Connection request (SYN)".into(),
        TCP if p.flags & 0x12 == 0x12 => "Connection accepted (SYN ACK)".into(),
        TCP if p.flags & 4 != 0 => "Connection reset (RST)".into(),
        TCP if p.flags & 1 != 0 => "Connection closing (FIN)".into(),
        TCP if p.payload.is_empty() => "Acknowledgement".into(),
        TCP => format!("Data, {} bytes", p.payload.len()),
        UDP => format!("Datagram, {} bytes", p.payload.len()),
        ICMP => match p.payload.first() {
            Some(8) => "Ping request".into(),
            Some(0) => "Ping reply".into(),
            Some(3) => "Destination unreachable".into(),
            Some(11) => "Time exceeded".into(),
            _ => "ICMP".into(),
        },
        ICMP6 => match p.payload.first() {
            Some(128) => "Ping request".into(),
            Some(129) => "Ping reply".into(),
            Some(133) | Some(134) => "Router discovery".into(),
            Some(135) | Some(136) => "Neighbour discovery".into(),
            _ => "ICMPv6".into(),
        },
        ARP => format!("Who has {}? Tell {}", p.dst, p.src),
        n => format!("IP protocol {n}"),
    }
}

fn mac(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// One wrapping of a packet, with the bytes it covers.
pub struct Layer {
    pub title: &'static str,
    /// What this part is for, in everyday words.
    pub plain: &'static str,
    pub from: usize,
    pub to: usize,
    pub fields: Vec<(&'static str, String)>,
}

/// Take a packet apart, outermost wrapping first.
pub fn layers(linktype: i32, d: &[u8]) -> Vec<Layer> {
    let mut out: Vec<Layer> = vec![];
    let mut add = |title, plain, from: usize, to: usize, fields| {
        let to = to.min(d.len());
        out.push(Layer { title, plain, from: from.min(to), to, fields });
    };
    let Some((et, o)) = link(linktype, d) else {
        return out;
    };
    if linktype == 1 {
        add("Ethernet", "The local hand-over: which device on your network passes this to which.", 0, o, vec![
            ("From device", mac(&d[6..12])),
            ("To device", mac(&d[0..6])),
        ]);
    } else if o > 0 {
        add("Link", "How this connection wraps packets.", 0, o, vec![("Type", linktype.to_string())]);
    }
    let (Some(n), Some(p)) = (network(et, o, d), parse(linktype, d)) else {
        return out;
    };
    if n.proto == ARP {
        add("ARP", "A shout across your local network to find out which device has an address.", o, d.len(), vec![
            ("Asking", n.src.to_string()),
            ("Looking for", n.dst.to_string()),
        ]);
        return out;
    }
    let v4 = et == 0x0800;
    add(if v4 { "IPv4" } else { "IPv6" }, "The address label: who it is from and who it is for.", o, n.off, vec![
        ("From", n.src.to_string()),
        ("To", n.dst.to_string()),
        ("Hops left", d.get(o + if v4 { 8 } else { 7 }).copied().unwrap_or(0).to_string()),
    ]);
    if !n.first {
        add("Fragment", "One piece of a packet that was too big to send whole.", n.off, n.end, vec![]);
        return out;
    }
    let body = n.end.saturating_sub(p.payload.len());
    let ports = vec![("From port", p.sp.to_string()), ("To port", p.dp.to_string())];
    match n.proto {
        TCP => {
            let mut f = ports;
            f.extend([
                ("Flags", flag_names(p.flags)),
                ("Sequence", p.seq.to_string()),
                ("Acknowledges", be32(d, n.off + 8).unwrap_or(0).to_string()),
                ("Window", be16(d, n.off + 14).unwrap_or(0).to_string()),
            ]);
            add("TCP", "Delivery with receipts: numbers each piece, so nothing is lost or out of order.", n.off, body, f);
        }
        UDP => add("UDP", "Quick delivery without receipts. Good for calls, games and lookups.", n.off, body, ports),
        _ => {}
    }
    if !p.payload.is_empty() {
        let (svc, class) = service(p.proto, p.sp, p.dp, p.payload);
        let plain = match class {
            SECURE => "The contents, locked. Only the two ends can read them.",
            LOOKUP => "A question or answer about where a name lives.",
            PLAIN => "The contents, readable by anyone along the way.",
            _ => "The contents being delivered.",
        };
        add(svc, plain, body, n.end, vec![
            ("Summary", info(&p, svc)),
            ("Size", format!("{} bytes", p.payload.len())),
        ]);
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tcp(src: [u8; 4], dst: [u8; 4], sp: u16, dp: u16, flags: u8, body: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; 12];
        d.extend([8, 0, 0x45, 0]);
        d.extend((40 + body.len() as u16).to_be_bytes());
        d.extend([0, 0, 0, 0, 64, 6, 0, 0]);
        d.extend(src);
        d.extend(dst);
        d.extend(sp.to_be_bytes());
        d.extend(dp.to_be_bytes());
        d.extend([0; 8]);
        d.extend([0x50, flags, 0, 0, 0, 0, 0, 0]);
        d.extend(body);
        d
    }

    pub fn hello(host: &str) -> Vec<u8> {
        let h = host.as_bytes();
        let n = h.len() as u16;
        let mut p = vec![0x16, 3, 1, 0, 0, 1, 0, 0, 0, 3, 3];
        p.extend([7; 32]);
        p.extend([0, 0, 2, 0x13, 1, 1, 0]);
        p.extend((n + 14).to_be_bytes());
        p.extend([0, 10, 0, 1, 0]); // an unrelated extension first
        p.extend([0, 0]);
        p.extend((n + 5).to_be_bytes());
        p.extend((n + 3).to_be_bytes());
        p.push(0);
        p.extend(n.to_be_bytes());
        p.extend(h);
        p
    }

    #[test]
    fn tcp_and_sni() {
        let d = tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x18, &hello("Example.com"));
        let p = parse(1, &d).unwrap();
        assert_eq!((p.sp, p.dp, p.proto), (5000, 443, TCP));
        assert_eq!(sni(p.payload).as_deref(), Some("example.com"));
        assert_eq!(service(p.proto, p.sp, p.dp, p.payload), ("TLS", SECURE));
        assert_eq!(layers(1, &d).len(), 4);
    }

    #[test]
    fn ethernet_padding_is_not_payload() {
        let mut d = tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x10, &[]);
        d.extend([0; 6]);
        assert!(parse(1, &d).unwrap().payload.is_empty());
    }

    #[test]
    fn dns_answer_with_compression() {
        let mut m = vec![0, 1, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
        m.extend(b"\x03foo\x03com\x00\x00\x01\x00\x01");
        m.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 9, 0, 4, 9, 8, 7, 6]);
        let r = dns(&m).unwrap();
        assert_eq!(r.question, "foo.com");
        assert_eq!(r.addrs, vec!["9.8.7.6".parse::<IpAddr>().unwrap()]);
    }

    #[test]
    fn hostile_input_never_panics() {
        // Compression pointer that points at itself.
        let mut m = vec![0, 1, 0x81, 0x80, 0, 1, 0, 0, 0, 0, 0, 0];
        m.extend([0xc0, 12]);
        assert!(dns(&m).is_none());
        // Every truncation and many corruptions of real frames.
        let full = tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x18, &hello("example.com"));
        let mut x = 12345u32;
        for lt in [0, 1, 101, 113, 276] {
            for n in 0..=full.len() {
                let mut d = full[..n].to_vec();
                for _ in 0..20 {
                    let _ = layers(lt, &d);
                    if n > 0 {
                        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                        d[(x >> 8) as usize % n] = x as u8;
                    }
                }
            }
        }
    }
}
