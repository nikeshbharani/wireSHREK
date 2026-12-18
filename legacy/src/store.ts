import { create } from "zustand";
import type {
  Flow,
  InterfaceInfo,
  PacketRecord,
} from "./types";
import {
  captureStatus,
  listInterfaces,
  onCaptureError,
  onCaptureStopped,
  onNameResolved,
  onPacketBatch,
  startCapture,
  stopCapture,
} from "./ipc";

/** Cap retained packets so memory/UI stay bounded under heavy traffic. */
const MAX_PACKETS = 5000;
/** Cap retained flows shown in the visualiser. */
const MAX_FLOWS = 400;

export type PacketSort = "time-desc" | "time-asc" | "size-desc" | "size-asc";
export type FlowSort = "bytes" | "packets" | "recent";

export interface Filters {
  text: string;
  protocol: string | null; // exact protocol match, e.g. "TCP"
  iface: string | null;
  layer: number | null; // OSI-ish bucket 2..7
  onlyRemote: boolean;
}

interface AppState {
  // Interfaces & capture lifecycle.
  interfaces: InterfaceInfo[];
  selectedIface: string | null;
  running: boolean;
  error: string | null;

  // Captured data.
  packets: PacketRecord[];
  flows: Map<string, Flow>;
  names: Map<string, string>; // ip -> resolved hostname
  totalBytes: number;
  totalPackets: number;

  // UI selection & controls.
  selectedPacketId: number | null;
  selectedPacket: PacketRecord | null;
  packetSort: PacketSort;
  flowSort: FlowSort;
  filters: Filters;
  paused: boolean;

  // Actions.
  init: () => Promise<void>;
  refreshInterfaces: () => Promise<void>;
  selectIface: (name: string) => void;
  toggleCapture: () => Promise<void>;
  clear: () => void;
  selectPacket: (id: number | null) => void;
  setPacketSort: (s: PacketSort) => void;
  setFlowSort: (s: FlowSort) => void;
  setFilter: (patch: Partial<Filters>) => void;
  setPaused: (p: boolean) => void;
}

/** Stable key for a bidirectional conversation + protocol. */
function flowKey(a: string, b: string, proto: string): string {
  const [x, y] = a < b ? [a, b] : [b, a];
  return `${x}|${y}|${proto}`;
}

let unlisteners: Array<() => void> = [];
// Guard so React StrictMode's double-mount doesn't register listeners twice.
let initialized = false;
// Buffer batches and commit them on a fixed interval so the UI does bounded
// work regardless of how fast packets arrive.
let pending: PacketRecord[] = [];
// Buffer reverse-DNS results and merge them on the same interval.
let pendingNames: Array<[string, string]> = [];
let flushTimer: ReturnType<typeof setTimeout> | null = null;
// Minimum gap between state commits (~7 commits/sec).
const FLUSH_MS = 140;

export const useStore = create<AppState>((set, get) => ({
  interfaces: [],
  selectedIface: null,
  running: false,
  error: null,

  packets: [],
  flows: new Map(),
  names: new Map(),
  totalBytes: 0,
  totalPackets: 0,

  selectedPacketId: null,
  selectedPacket: null,
  packetSort: "time-desc",
  flowSort: "bytes",
  filters: {
    text: "",
    protocol: null,
    iface: null,
    layer: null,
    onlyRemote: false,
  },
  paused: false,

  async init() {
    await get().refreshInterfaces();

    const status = await captureStatus();
    set({ running: status.running, selectedIface: status.iface ?? get().selectedIface });

    // Register backend event streams exactly once, even if init runs twice
    // (React StrictMode double-invokes effects in development).
    if (initialized) return;
    initialized = true;

    unlisteners.push(
      await onPacketBatch((batch) => {
        if (get().paused) return;
        pending.push(...batch);
        scheduleFlush(set, get);
      })
    );
    unlisteners.push(
      await onNameResolved(({ ip, name }) => {
        pendingNames.push([ip, name]);
        scheduleFlush(set, get);
      })
    );
    unlisteners.push(await onCaptureError((msg) => set({ error: msg, running: false })));
    unlisteners.push(await onCaptureStopped(() => set({ running: false })));
  },

  async refreshInterfaces() {
    try {
      const ifaces = await listInterfaces();
      const sel =
        get().selectedIface ?? ifaces.find((i) => i.up && !i.loopback)?.name ?? null;
      set({ interfaces: ifaces, selectedIface: sel });
    } catch (e) {
      set({ error: String(e) });
    }
  },

  selectIface(name) {
    set({ selectedIface: name });
  },

  async toggleCapture() {
    const { running, selectedIface } = get();
    try {
      if (running) {
        await stopCapture();
        set({ running: false });
      } else if (selectedIface) {
        set({ error: null });
        await startCapture(selectedIface);
        set({ running: true });
      }
    } catch (e) {
      set({ error: String(e), running: false });
    }
  },

  clear() {
    pending = [];
    set({
      packets: [],
      flows: new Map(),
      totalBytes: 0,
      totalPackets: 0,
      selectedPacketId: null,
      selectedPacket: null,
    });
  },

  selectPacket(id) {
    if (id == null) {
      set({ selectedPacketId: null, selectedPacket: null });
      return;
    }
    // Snapshot the record so the detail panel survives ring-buffer eviction.
    const found = get().packets.find((p) => p.id === id) ?? get().selectedPacket;
    set({ selectedPacketId: id, selectedPacket: found });
  },
  setPacketSort(s) {
    set({ packetSort: s });
  },
  setFlowSort(s) {
    set({ flowSort: s });
  },
  setFilter(patch) {
    set({ filters: { ...get().filters, ...patch } });
  },
  setPaused(p) {
    set({ paused: p });
    if (!p) scheduleFlush(set, get);
  },
}));

/** Throttle flushes to at most one every FLUSH_MS to bound UI work. */
function scheduleFlush(
  set: (partial: Partial<AppState>) => void,
  get: () => AppState
) {
  if (flushTimer != null) return;
  flushTimer = setTimeout(() => {
    flushTimer = null;
    doFlush(set, get);
    // Keep draining while data is still arriving.
    if (pending.length > 0 || pendingNames.length > 0) scheduleFlush(set, get);
  }, FLUSH_MS);
}

/** Commit buffered packets and name resolutions into state as one batch. */
function doFlush(
  set: (partial: Partial<AppState>) => void,
  get: () => AppState
) {
  if (pending.length === 0 && pendingNames.length === 0) return;

  const state = get();

  // Merge any buffered reverse-DNS names in a single Map copy.
  let names = state.names;
  if (pendingNames.length > 0) {
    names = new Map(state.names);
    for (const [ip, name] of pendingNames) names.set(ip, name);
    pendingNames = [];
  }

  if (pending.length === 0) {
    set({ names });
    return;
  }

  const incoming = pending;
  pending = [];

  // Append + trim packet ring buffer.
  let packets = state.packets.concat(incoming);
  if (packets.length > MAX_PACKETS) {
    packets = packets.slice(packets.length - MAX_PACKETS);
  }

  // Update flow aggregation.
  const flows = new Map(state.flows);
  let addedBytes = 0;
  for (const p of incoming) {
    addedBytes += p.len;
    const key = flowKey(p.src.ip, p.dst.ip, p.protocol);
    const existing = flows.get(key);
    if (existing) {
      existing.packets += 1;
      existing.bytes += p.len;
      existing.lastTs = p.ts_ms;
      existing.lastId = p.id;
      existing.protocol = p.protocol;
    } else {
      flows.set(key, {
        key,
        srcIp: p.src.ip,
        dstIp: p.dst.ip,
        srcName: p.src.name,
        dstName: p.dst.name,
        srcKind: p.src.kind,
        dstKind: p.dst.kind,
        protocol: p.protocol,
        packets: 1,
        bytes: p.len,
        lastTs: p.ts_ms,
        lastId: p.id,
      });
    }
  }

  // Evict least-recently-used flows if we exceed the cap.
  if (flows.size > MAX_FLOWS) {
    const sorted = [...flows.values()].sort((a, b) => a.lastTs - b.lastTs);
    const drop = flows.size - MAX_FLOWS;
    for (let i = 0; i < drop; i++) flows.delete(sorted[i].key);
  }

  set({
    packets,
    flows,
    names,
    totalBytes: state.totalBytes + addedBytes,
    totalPackets: state.totalPackets + incoming.length,
  });
}

/** Tear down event listeners. Kept for completeness; not called in dev so the
 *  StrictMode remount doesn't drop the single set of listeners. */
export function disposeStore() {
  unlisteners.forEach((u) => u());
  unlisteners = [];
  initialized = false;
}
