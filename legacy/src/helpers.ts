import type {
  EndpointKind,
  Flow,
  PacketRecord,
} from "./types";
import type { Filters, FlowSort, PacketSort } from "./store";

/** Colour palette keyed by endpoint classification. */
export const KIND_COLORS: Record<EndpointKind, string> = {
  you: "#4ade80",
  local: "#38bdf8",
  loopback: "#a78bfa",
  multicast: "#f472b6",
  remote: "#fbbf24",
};

/** Same palette as 0xRRGGBB numbers for PixiJS. */
export const KIND_COLORS_HEX: Record<EndpointKind, number> = {
  you: 0x4ade80,
  local: 0x38bdf8,
  loopback: 0xa78bfa,
  multicast: 0xf472b6,
  remote: 0xfbbf24,
};

/** Colour per protocol for flow lines and list rows. */
export function protocolColor(proto: string): string {
  switch (proto) {
    case "TCP":
      return "#60a5fa";
    case "UDP":
      return "#34d399";
    case "DNS":
    case "mDNS":
      return "#f472b6";
    case "TLS":
      return "#c084fc";
    case "HTTP":
      return "#f59e0b";
    case "ICMP":
    case "ICMPv6":
      return "#fb7185";
    default:
      return "#94a3b8";
  }
}

/**
 * Best display name for an endpoint: a live-resolved hostname wins, then the
 * name the backend embedded, then a shortened raw IP.
 */
export function displayName(
  ip: string,
  embeddedName: string | null,
  kind: EndpointKind,
  names: Map<string, string>
): string {
  const resolved = names.get(ip);
  if (resolved) return resolved;
  if (embeddedName) return embeddedName;
  if (kind === "multicast") return "Multicast";
  return ip;
}

/** Human-readable byte size. */
export function humanBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

/** Format a millisecond epoch timestamp as HH:MM:SS.mmm. */
export function formatTime(ms: number): string {
  const d = new Date(ms);
  const p = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}.${p(
    d.getMilliseconds(),
    3
  )}`;
}

/** Apply the active filters to a packet. */
export function packetMatches(p: PacketRecord, f: Filters): boolean {
  if (f.protocol && p.protocol !== f.protocol) return false;
  if (f.iface && p.iface !== f.iface) return false;
  if (f.layer && p.layer !== f.layer) return false;
  if (f.onlyRemote && p.src.kind !== "remote" && p.dst.kind !== "remote")
    return false;
  if (f.text) {
    const t = f.text.toLowerCase();
    const hay = `${p.protocol} ${p.info} ${p.src.ip} ${p.dst.ip} ${
      p.src.name ?? ""
    } ${p.dst.name ?? ""}`.toLowerCase();
    if (!hay.includes(t)) return false;
  }
  return true;
}

/** Filter + sort packets for the list view. */
export function selectPackets(
  packets: PacketRecord[],
  filters: Filters,
  sort: PacketSort
): PacketRecord[] {
  const filtered = packets.filter((p) => packetMatches(p, filters));
  const cmp: Record<PacketSort, (a: PacketRecord, b: PacketRecord) => number> = {
    "time-desc": (a, b) => b.id - a.id,
    "time-asc": (a, b) => a.id - b.id,
    "size-desc": (a, b) => b.len - a.len,
    "size-asc": (a, b) => a.len - b.len,
  };
  return filtered.sort(cmp[sort]);
}

/** Filter + sort flows for the visualiser and flow table. */
export function selectFlows(
  flows: Map<string, Flow>,
  filters: Filters,
  sort: FlowSort
): Flow[] {
  let list = [...flows.values()];
  if (filters.protocol) list = list.filter((f) => f.protocol === filters.protocol);
  if (filters.onlyRemote)
    list = list.filter((f) => f.srcKind === "remote" || f.dstKind === "remote");
  if (filters.text) {
    const t = filters.text.toLowerCase();
    list = list.filter((f) =>
      `${f.srcIp} ${f.dstIp} ${f.srcName ?? ""} ${f.dstName ?? ""} ${f.protocol}`
        .toLowerCase()
        .includes(t)
    );
  }
  const cmp: Record<FlowSort, (a: Flow, b: Flow) => number> = {
    bytes: (a, b) => b.bytes - a.bytes,
    packets: (a, b) => b.packets - a.packets,
    recent: (a, b) => b.lastTs - a.lastTs,
  };
  return list.sort(cmp[sort]);
}
