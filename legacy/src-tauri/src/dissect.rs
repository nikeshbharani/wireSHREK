//! Turn raw captured bytes into a structured [`PacketRecord`].
//!
//! We use `etherparse` for fast, allocation-light dissection of the link,
//! network and transport layers, then add a light application-layer guess
//! (by well-known port) plus minimal DNS question extraction. The goal is a
//! Wireshark-style expandable tree without pulling in a heavyweight dissector.

use crate::model::{Endpoint, EndpointKind, Field, LayerNode, PacketRecord};
use crate::naming;
use etherparse::{NetSlice, SlicedPacket, TransportSlice};
use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum bytes shown in the hex preview to keep IPC payloads small.
const HEX_PREVIEW_BYTES: usize = 96;

/// Parsed link-layer offsets for the various datalink types we support.
enum LinkStart<'a> {
    Ethernet(&'a [u8]),
    /// Payload already at the IP layer (raw IP, BSD loopback, VPN tunnels).
    Ip(&'a [u8]),
    Unsupported,
}

/// Strip the datalink header based on libpcap's linktype and hand back the
/// slice where higher-layer parsing should begin.
fn strip_link(linktype: i32, data: &[u8]) -> LinkStart<'_> {
    match linktype {
        // DLT_EN10MB — standard Ethernet.
        1 => LinkStart::Ethernet(data),
        // DLT_NULL / DLT_LOOP — 4-byte BSD address-family header, then IP.
        0 | 108 => {
            if data.len() > 4 {
                LinkStart::Ip(&data[4..])
            } else {
                LinkStart::Unsupported
            }
        }
        // DLT_RAW and friends — payload is already an IP packet. Common on
        // macOS utun VPN tunnels and Linux tun devices.
        12 | 14 | 101 => LinkStart::Ip(data),
        _ => LinkStart::Unsupported,
    }
}

/// Dissect one packet. `id` is the capture sequence number, `iface` the device
/// name, `linktype` the pcap datalink id and `data` the captured bytes.
pub fn dissect(id: u64, iface: &str, linktype: i32, data: &[u8]) -> Option<PacketRecord> {
    let mut layers: Vec<LayerNode> = Vec::with_capacity(4);

    let (net_slice, transport) = match strip_link(linktype, data) {
        LinkStart::Ethernet(bytes) => {
            let parsed = SlicedPacket::from_ethernet(bytes).ok()?;
            if let Some(link) = link_layer_fields(&parsed) {
                layers.push(link);
            }
            (parsed.net, parsed.transport)
        }
        LinkStart::Ip(bytes) => {
            let parsed = SlicedPacket::from_ip(bytes).ok()?;
            (parsed.net, parsed.transport)
        }
        LinkStart::Unsupported => return None,
    };

    // Network layer is required for a useful record.
    let (src_ip, dst_ip, mut protocol, mut layer, net_node) = network_layer(net_slice?)?;
    layers.push(net_node);

    let mut src_port = None;
    let mut dst_port = None;
    let info;

    // Transport layer.
    match &transport {
        Some(TransportSlice::Tcp(tcp)) => {
            src_port = Some(tcp.source_port());
            dst_port = Some(tcp.destination_port());
            protocol = "TCP".into();
            layer = 4;
            let flags = tcp_flags(tcp);
            info = format!(
                "{} \u{2192} {} [{}] Seq={} Ack={} Win={} Len={}",
                tcp.source_port(),
                tcp.destination_port(),
                flags,
                tcp.sequence_number(),
                tcp.acknowledgment_number(),
                tcp.window_size(),
                tcp.payload().len()
            );
            layers.push(LayerNode {
                title: "Transmission Control Protocol".into(),
                fields: vec![
                    Field { name: "Source Port".into(), value: tcp.source_port().to_string() },
                    Field { name: "Destination Port".into(), value: tcp.destination_port().to_string() },
                    Field { name: "Sequence Number".into(), value: tcp.sequence_number().to_string() },
                    Field { name: "Acknowledgment".into(), value: tcp.acknowledgment_number().to_string() },
                    Field { name: "Flags".into(), value: flags.clone() },
                    Field { name: "Window".into(), value: tcp.window_size().to_string() },
                    Field { name: "Payload Length".into(), value: tcp.payload().len().to_string() },
                ],
            });
            if let Some((name, node)) = app_layer(tcp.source_port(), tcp.destination_port(), tcp.payload()) {
                protocol = name;
                layer = 7;
                layers.push(node);
            }
        }
        Some(TransportSlice::Udp(udp)) => {
            src_port = Some(udp.source_port());
            dst_port = Some(udp.destination_port());
            protocol = "UDP".into();
            layer = 4;
            info = format!(
                "{} \u{2192} {} Len={}",
                udp.source_port(),
                udp.destination_port(),
                udp.payload().len()
            );
            layers.push(LayerNode {
                title: "User Datagram Protocol".into(),
                fields: vec![
                    Field { name: "Source Port".into(), value: udp.source_port().to_string() },
                    Field { name: "Destination Port".into(), value: udp.destination_port().to_string() },
                    Field { name: "Length".into(), value: udp.length().to_string() },
                ],
            });
            if let Some((name, node)) = app_layer(udp.source_port(), udp.destination_port(), udp.payload()) {
                protocol = name;
                layer = 7;
                layers.push(node);
            }
        }
        Some(TransportSlice::Icmpv4(_)) => {
            protocol = "ICMP".into();
            layer = 3;
            info = "ICMPv4".into();
            layers.push(LayerNode { title: "Internet Control Message Protocol".into(), fields: vec![] });
        }
        Some(TransportSlice::Icmpv6(_)) => {
            protocol = "ICMPv6".into();
            layer = 3;
            info = "ICMPv6".into();
            layers.push(LayerNode { title: "Internet Control Message Protocol v6".into(), fields: vec![] });
        }
        _ => {
            info = protocol.clone();
        }
    }

    // Classify + name both endpoints.
    let src_kind = naming::classify(&src_ip);
    let dst_kind = naming::classify(&dst_ip);
    let outbound = src_kind == EndpointKind::You;

    let src = Endpoint {
        ip: src_ip.to_string(),
        port: src_port,
        kind: src_kind,
        name: naming::name_for(&src_ip, src_kind),
    };
    let dst = Endpoint {
        ip: dst_ip.to_string(),
        port: dst_port,
        kind: dst_kind,
        name: naming::name_for(&dst_ip, dst_kind),
    };

    Some(PacketRecord {
        id,
        ts_ms: now_ms(),
        iface: iface.to_string(),
        len: data.len() as u32,
        protocol,
        layer,
        outbound,
        src,
        dst,
        info,
        layers,
        hex_preview: hex_preview(data),
    })
}

/// Build the Ethernet layer node and return it (source/destination MAC).
fn link_layer_fields(parsed: &SlicedPacket) -> Option<LayerNode> {
    use etherparse::LinkSlice;
    match parsed.link.as_ref()? {
        LinkSlice::Ethernet2(eth) => Some(LayerNode {
            title: "Ethernet II".into(),
            fields: vec![
                Field { name: "Source MAC".into(), value: mac(eth.source()) },
                Field { name: "Destination MAC".into(), value: mac(eth.destination()) },
                Field { name: "EtherType".into(), value: format!("0x{:04x}", u16::from(eth.ether_type())) },
            ],
        }),
        _ => None,
    }
}

/// Extract addresses + build the IP layer node.
fn network_layer(net: NetSlice) -> Option<(IpAddr, IpAddr, String, u8, LayerNode)> {
    match net {
        NetSlice::Ipv4(ipv4) => {
            let h = ipv4.header();
            let src = IpAddr::V4(h.source_addr());
            let dst = IpAddr::V4(h.destination_addr());
            let node = LayerNode {
                title: "Internet Protocol Version 4".into(),
                fields: vec![
                    Field { name: "Source".into(), value: src.to_string() },
                    Field { name: "Destination".into(), value: dst.to_string() },
                    Field { name: "TTL".into(), value: h.ttl().to_string() },
                    Field { name: "Protocol".into(), value: format!("{:?}", h.protocol()) },
                    Field { name: "Total Length".into(), value: h.total_len().to_string() },
                ],
            };
            Some((src, dst, "IPv4".into(), 3, node))
        }
        NetSlice::Ipv6(ipv6) => {
            let h = ipv6.header();
            let src = IpAddr::V6(h.source_addr());
            let dst = IpAddr::V6(h.destination_addr());
            let node = LayerNode {
                title: "Internet Protocol Version 6".into(),
                fields: vec![
                    Field { name: "Source".into(), value: src.to_string() },
                    Field { name: "Destination".into(), value: dst.to_string() },
                    Field { name: "Hop Limit".into(), value: h.hop_limit().to_string() },
                    Field { name: "Next Header".into(), value: format!("{:?}", h.next_header()) },
                ],
            };
            Some((src, dst, "IPv6".into(), 3, node))
        }
    }
}

/// Compose the TCP flag string, Wireshark-style.
fn tcp_flags(tcp: &etherparse::TcpSlice) -> String {
    let mut f = Vec::new();
    if tcp.syn() { f.push("SYN"); }
    if tcp.ack() { f.push("ACK"); }
    if tcp.fin() { f.push("FIN"); }
    if tcp.rst() { f.push("RST"); }
    if tcp.psh() { f.push("PSH"); }
    if tcp.urg() { f.push("URG"); }
    if f.is_empty() { f.push("NONE"); }
    f.join(", ")
}

/// Guess the application protocol from well-known ports and, for DNS, pull the
/// first question name out of the payload.
fn app_layer(sport: u16, dport: u16, payload: &[u8]) -> Option<(String, LayerNode)> {
    let port = |p: u16| p == sport || p == dport;
    if port(53) {
        let node = dns_node(payload);
        return Some(("DNS".into(), node));
    }
    if port(443) {
        return Some(("TLS".into(), LayerNode { title: "Transport Layer Security".into(), fields: vec![] }));
    }
    if port(80) {
        return Some(("HTTP".into(), LayerNode { title: "Hypertext Transfer Protocol".into(), fields: vec![] }));
    }
    if port(123) {
        return Some(("NTP".into(), LayerNode { title: "Network Time Protocol".into(), fields: vec![] }));
    }
    if port(67) || port(68) {
        return Some(("DHCP".into(), LayerNode { title: "Dynamic Host Configuration Protocol".into(), fields: vec![] }));
    }
    if port(5353) {
        return Some(("mDNS".into(), dns_node(payload)));
    }
    if port(22) {
        return Some(("SSH".into(), LayerNode { title: "Secure Shell".into(), fields: vec![] }));
    }
    if port(3478) {
        return Some(("STUN".into(), LayerNode { title: "Session Traversal Utilities for NAT".into(), fields: vec![] }));
    }
    None
}

/// Minimal DNS parse: extract the first question's QNAME. Enough to show which
/// hostname is being looked up without a full DNS library.
fn dns_node(payload: &[u8]) -> LayerNode {
    let mut fields = Vec::new();
    if let Some(qname) = dns_first_qname(payload) {
        fields.push(Field { name: "Query".into(), value: qname });
    }
    LayerNode { title: "Domain Name System".into(), fields }
}

/// Walk the DNS header + first question to reconstruct the dotted name.
fn dns_first_qname(payload: &[u8]) -> Option<String> {
    // Header is 12 bytes; questions start after it.
    if payload.len() < 13 {
        return None;
    }
    let mut i = 12;
    let mut labels = Vec::new();
    while i < payload.len() {
        let len = payload[i] as usize;
        if len == 0 {
            break;
        }
        // Compression pointers shouldn't appear in a question's first name.
        if len & 0xC0 != 0 {
            return None;
        }
        i += 1;
        if i + len > payload.len() {
            return None;
        }
        labels.push(String::from_utf8_lossy(&payload[i..i + len]).to_string());
        i += len;
    }
    if labels.is_empty() {
        None
    } else {
        Some(labels.join("."))
    }
}

/// Format 6 bytes as a colon-separated MAC address.
fn mac(bytes: [u8; 6]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect::<Vec<_>>().join(":")
}

/// Hex-encode the first bytes of the frame for the byte view.
fn hex_preview(data: &[u8]) -> String {
    let n = data.len().min(HEX_PREVIEW_BYTES);
    data[..n].iter().map(|b| format!("{:02x}", b)).collect::<Vec<_>>().join(" ")
}

/// Current wall-clock time in milliseconds since the epoch.
fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}
