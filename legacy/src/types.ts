// TypeScript mirror of the Rust `model.rs` structs. Keep field names in sync.

export type EndpointKind =
  | "you"
  | "local"
  | "loopback"
  | "multicast"
  | "remote";

export interface Endpoint {
  ip: string;
  port: number | null;
  kind: EndpointKind;
  name: string | null;
}

export interface Field {
  name: string;
  value: string;
}

export interface LayerNode {
  title: string;
  fields: Field[];
}

export interface PacketRecord {
  id: number;
  ts_ms: number;
  iface: string;
  len: number;
  protocol: string;
  layer: number;
  outbound: boolean;
  src: Endpoint;
  dst: Endpoint;
  info: string;
  layers: LayerNode[];
  hex_preview: string;
}

export type InterfaceKind =
  | "physical"
  | "virtual"
  | "vpn"
  | "loopback"
  | "unknown";

export interface InterfaceInfo {
  name: string;
  description: string | null;
  addresses: string[];
  up: boolean;
  loopback: boolean;
  kind: InterfaceKind;
}

export interface CaptureStatus {
  running: boolean;
  iface: string | null;
}

export interface NameResolved {
  ip: string;
  name: string;
}

/** Aggregated stats for one source<->destination conversation. */
export interface Flow {
  key: string;
  srcIp: string;
  dstIp: string;
  srcName: string | null;
  dstName: string | null;
  srcKind: EndpointKind;
  dstKind: EndpointKind;
  protocol: string;
  packets: number;
  bytes: number;
  lastTs: number;
  lastId: number;
}
