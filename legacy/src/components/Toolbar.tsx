import { useMemo } from "react";
import { useStore } from "../store";
import { LiveStats } from "./LiveStats";
import type { InterfaceInfo } from "../types";

const KIND_LABEL: Record<string, string> = {
  physical: "Physical",
  virtual: "Virtual",
  vpn: "VPN / Tunnel",
  loopback: "Loopback",
  unknown: "Other",
};

const PROTOCOLS = ["TCP", "UDP", "DNS", "TLS", "HTTP", "ICMP", "mDNS"];
const LAYERS: { label: string; value: number }[] = [
  { label: "L3 Network", value: 3 },
  { label: "L4 Transport", value: 4 },
  { label: "L7 Application", value: 7 },
];

export function Toolbar() {
  const interfaces = useStore((s) => s.interfaces);
  const selectedIface = useStore((s) => s.selectedIface);
  const running = useStore((s) => s.running);
  const paused = useStore((s) => s.paused);
  const filters = useStore((s) => s.filters);
  const error = useStore((s) => s.error);

  const selectIface = useStore((s) => s.selectIface);
  const toggleCapture = useStore((s) => s.toggleCapture);
  const clear = useStore((s) => s.clear);
  const setFilter = useStore((s) => s.setFilter);
  const setPaused = useStore((s) => s.setPaused);
  const refreshInterfaces = useStore((s) => s.refreshInterfaces);

  const grouped = useMemo(() => groupInterfaces(interfaces), [interfaces]);

  return (
    <div className="toolbar">
      <div className="brand">
        <span className="logo">👁️</span>
        <span className="brand-name">Wireshrek</span>
      </div>

      <select
        className="iface-select"
        value={selectedIface ?? ""}
        disabled={running}
        onChange={(e) => selectIface(e.target.value)}
        title="Capture interface"
      >
        {Object.entries(grouped).map(([kind, list]) => (
          <optgroup key={kind} label={KIND_LABEL[kind] ?? kind}>
            {list.map((i) => (
              <option key={i.name} value={i.name}>
                {i.name}
                {i.addresses[0] ? ` \u2014 ${i.addresses[0]}` : ""}
                {i.up ? "" : " (down)"}
              </option>
            ))}
          </optgroup>
        ))}
      </select>

      <button
        className="icon-btn"
        onClick={refreshInterfaces}
        disabled={running}
        title="Refresh interfaces"
      >
        ↻
      </button>

      <button
        className={`capture-btn${running ? " stop" : " start"}`}
        onClick={toggleCapture}
        disabled={!selectedIface}
      >
        {running ? "\u25a0 Stop" : "\u25b6 Start"}
      </button>

      <button
        className="ghost-btn"
        onClick={() => setPaused(!paused)}
        disabled={!running}
        title="Pause live updates (capture keeps running)"
      >
        {paused ? "Resume" : "Pause"}
      </button>

      <button className="ghost-btn" onClick={clear} title="Clear captured data">
        Clear
      </button>

      <div className="divider" />

      <input
        className="filter-input"
        placeholder="Filter: ip, host, port, protocol…"
        value={filters.text}
        onChange={(e) => setFilter({ text: e.target.value })}
      />

      <select
        className="mini-select"
        value={filters.protocol ?? ""}
        onChange={(e) => setFilter({ protocol: e.target.value || null })}
        title="Protocol"
      >
        <option value="">All protocols</option>
        {PROTOCOLS.map((p) => (
          <option key={p} value={p}>
            {p}
          </option>
        ))}
      </select>

      <select
        className="mini-select"
        value={filters.layer ?? ""}
        onChange={(e) =>
          setFilter({ layer: e.target.value ? Number(e.target.value) : null })
        }
        title="Layer"
      >
        <option value="">All layers</option>
        {LAYERS.map((l) => (
          <option key={l.value} value={l.value}>
            {l.label}
          </option>
        ))}
      </select>

      <label className="toggle">
        <input
          type="checkbox"
          checked={filters.onlyRemote}
          onChange={(e) => setFilter({ onlyRemote: e.target.checked })}
        />
        Internet only
      </label>

      <div className="spacer" />

      <LiveStats />

      {error && <div className="error-pill" title={error}>{error}</div>}
    </div>
  );
}

function groupInterfaces(
  list: InterfaceInfo[]
): Record<string, InterfaceInfo[]> {
  const order = ["physical", "vpn", "virtual", "loopback", "unknown"];
  const out: Record<string, InterfaceInfo[]> = {};
  for (const k of order) out[k] = [];
  for (const i of list) (out[i.kind] ?? (out[i.kind] = [])).push(i);
  // Drop empty groups.
  for (const k of Object.keys(out)) if (out[k].length === 0) delete out[k];
  return out;
}
