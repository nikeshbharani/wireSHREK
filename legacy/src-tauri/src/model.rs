//! Shared data model.
//!
//! Every struct here derives `Serialize` so it can cross the Tauri IPC bridge
//! as JSON and be consumed directly by the TypeScript frontend. Keep the field
//! names in sync with `src/types.ts`.

use serde::Serialize;

/// How we labelled an IP address for human-friendly display.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EndpointKind {
    /// One of this machine's own addresses.
    You,
    /// An address inside a private/LAN range (RFC1918, link-local, CGNAT).
    Local,
    /// A loopback address (127.0.0.0/8, ::1).
    Loopback,
    /// A multicast/broadcast destination.
    Multicast,
    /// A public, routable internet address.
    Remote,
}

/// One side of a conversation.
#[derive(Debug, Clone, Serialize)]
pub struct Endpoint {
    /// Raw address, e.g. "192.168.1.10" or "2606:4700::1".
    pub ip: String,
    /// Transport port, if the packet had one.
    pub port: Option<u16>,
    /// Classification used for colouring and grouping in the UI.
    pub kind: EndpointKind,
    /// Best human name we have: reverse-DNS host, "You", "Local device", etc.
    /// Filled in lazily; may be `None` until resolution completes.
    pub name: Option<String>,
}

/// A single node in the Wireshark-style expandable detail tree.
#[derive(Debug, Clone, Serialize)]
pub struct LayerNode {
    /// Layer title, e.g. "Internet Protocol Version 4".
    pub title: String,
    /// Flat key/value fields for this layer.
    pub fields: Vec<Field>,
}

/// A single labelled field within a layer.
#[derive(Debug, Clone, Serialize)]
pub struct Field {
    pub name: String,
    pub value: String,
}

/// The fully dissected packet sent to the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct PacketRecord {
    /// Monotonic sequence number assigned on capture.
    pub id: u64,
    /// Capture timestamp in milliseconds since the Unix epoch.
    pub ts_ms: f64,
    /// Interface the packet was seen on.
    pub iface: String,
    /// Total captured length in bytes.
    pub len: u32,
    /// Highest-level protocol we identified, e.g. "TCP", "DNS", "TLS".
    pub protocol: String,
    /// OSI-ish layer bucket for layer-wise views (2..=7).
    pub layer: u8,
    /// Direction relative to this host.
    pub outbound: bool,
    /// Source endpoint.
    pub src: Endpoint,
    /// Destination endpoint.
    pub dst: Endpoint,
    /// One-line human summary, e.g. "443 -> 51514 [ACK] Seq=1 Len=0".
    pub info: String,
    /// Expandable per-layer detail for the drill-down panel.
    pub layers: Vec<LayerNode>,
    /// First N raw bytes, hex-encoded, for the byte view (capped).
    pub hex_preview: String,
}

/// Metadata about a capturable network interface.
#[derive(Debug, Clone, Serialize)]
pub struct InterfaceInfo {
    /// System device name, e.g. "en0", "utun4", "eth0".
    pub name: String,
    /// Friendlier description when the OS provides one.
    pub description: Option<String>,
    /// Addresses bound to the interface.
    pub addresses: Vec<String>,
    /// True if the device appears to be up/running.
    pub up: bool,
    /// True if this looks like a loopback device.
    pub loopback: bool,
    /// Coarse guess at the adapter category for the UI grouping.
    pub kind: InterfaceKind,
}

/// Coarse classification of an adapter for grouping (physical / virtual / VPN).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InterfaceKind {
    Physical,
    Virtual,
    Vpn,
    Loopback,
    Unknown,
}
