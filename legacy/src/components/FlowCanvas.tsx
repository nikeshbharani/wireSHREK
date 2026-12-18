import { useEffect, useRef } from "react";
import { useStore } from "../store";
import type { Flow } from "../types";
import { KIND_COLORS, displayName, protocolColor, selectFlows } from "../helpers";

/** A packet animating from one node to another along a flow edge. */
interface Particle {
  fromX: number;
  fromY: number;
  toX: number;
  toY: number;
  t: number;
  speed: number;
  color: string;
}

/** Cached node with a stable screen position. */
interface Node {
  ip: string;
  x: number;
  y: number;
  kind: keyof typeof KIND_COLORS;
  label: string;
}

interface Edge {
  a: Node;
  b: Node;
  color: string;
  width: number;
}

/** Angular sector (radians) and ring radius factor per endpoint kind. */
const SECTORS: Record<string, { start: number; end: number; radius: number }> = {
  you: { start: 0, end: 0, radius: 0 },
  local: { start: Math.PI * 0.6, end: Math.PI * 1.4, radius: 0.55 },
  remote: { start: -Math.PI * 0.4, end: Math.PI * 0.4, radius: 0.92 },
  multicast: { start: Math.PI * 1.4, end: Math.PI * 1.6, radius: 0.72 },
  loopback: { start: Math.PI * 0.4, end: Math.PI * 0.6, radius: 0.4 },
};

const BUILD_INTERVAL = 300;
const MAX_FLOWS_DRAWN = 90;
const MAX_PARTICLES = 400;
const BG = "#0b1120";

function hash01(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return ((h >>> 0) % 10000) / 10000;
}

const parlog = (n: number) => Math.log2(n + 1);

/**
 * Live flow visualiser rendered with the 2D canvas API — no WebGL/WebGPU, so it
 * renders reliably in the Tauri webview. The whole scene is redrawn each frame;
 * node positions and edges are recomputed on a throttle.
 */
export function FlowCanvas() {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current!;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      console.error("Wireshrek: 2D canvas context unavailable");
      return;
    }

    const nodes = new Map<string, Node>();
    let edges: Edge[] = [];
    const particles: Particle[] = [];
    const prevCounts = new Map<string, number>();

    let w = 0;
    let h = 0;
    let dpr = 1;
    let raf = 0;
    let last = performance.now();
    let lastBuild = 0;

    const resize = () => {
      dpr = window.devicePixelRatio || 1;
      w = canvas.clientWidth;
      h = canvas.clientHeight;
      canvas.width = Math.max(1, Math.floor(w * dpr));
      canvas.height = Math.max(1, Math.floor(h * dpr));
      nodes.clear(); // positions depend on size
    };

    const ro = new ResizeObserver(resize);
    ro.observe(canvas);
    resize();

    const build = () => {
      const store = useStore.getState();
      const cx = w / 2;
      const cy = h / 2;
      const ring = Math.min(w, h) * 0.42;

      const shown = selectFlows(store.flows, store.filters, store.flowSort).slice(
        0,
        MAX_FLOWS_DRAWN
      );

      const needed = new Set<string>();
      const ensureNode = (ip: string, kind: Node["kind"], name: string | null) => {
        needed.add(ip);
        let node = nodes.get(ip);
        if (!node) {
          const sector = SECTORS[kind] ?? SECTORS.remote;
          let x = cx;
          let y = cy;
          if (kind !== "you") {
            const a = sector.start + hash01(ip) * (sector.end - sector.start);
            x = cx + Math.cos(a) * ring * sector.radius;
            y = cy + Math.sin(a) * ring * sector.radius;
          }
          node = { ip, x, y, kind, label: displayName(ip, name, kind, store.names) };
          nodes.set(ip, node);
        } else {
          // Refresh label as reverse-DNS names arrive.
          node.label = displayName(ip, name, kind, store.names);
        }
        return node;
      };

      edges = [];
      for (const f of shown) {
        const a = ensureNode(f.srcIp, f.srcKind as Node["kind"], f.srcName);
        const b = ensureNode(f.dstIp, f.dstKind as Node["kind"], f.dstName);
        edges.push({
          a,
          b,
          color: protocolColor(f.protocol),
          width: Math.max(0.6, parlog(f.bytes) * 0.4),
        });
        spawnParticles(f, a, b, particles, prevCounts);
      }

      for (const ip of [...nodes.keys()]) {
        if (!needed.has(ip)) nodes.delete(ip);
      }
    };

    const frame = (now: number) => {
      const dt = (now - last) / 1000;
      last = now;

      if (now - lastBuild >= BUILD_INTERVAL) {
        lastBuild = now;
        build();
      }

      // Advance particles.
      for (let i = particles.length - 1; i >= 0; i--) {
        particles[i].t += particles[i].speed * dt;
        if (particles[i].t >= 1) particles.splice(i, 1);
      }

      // Draw.
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.fillStyle = BG;
      ctx.fillRect(0, 0, w, h);

      const cx = w / 2;
      const cy = h / 2;

      // Central hub — always visible so the canvas reads as "alive".
      ctx.beginPath();
      ctx.arc(cx, cy, 14, 0, Math.PI * 2);
      ctx.strokeStyle = "rgba(74,222,128,0.35)";
      ctx.lineWidth = 2;
      ctx.stroke();
      ctx.beginPath();
      ctx.arc(cx, cy, 4, 0, Math.PI * 2);
      ctx.fillStyle = "rgba(74,222,128,0.6)";
      ctx.fill();

      // Edges.
      ctx.globalAlpha = 0.25;
      for (const e of edges) {
        ctx.beginPath();
        ctx.moveTo(e.a.x, e.a.y);
        ctx.lineTo(e.b.x, e.b.y);
        ctx.strokeStyle = e.color;
        ctx.lineWidth = e.width;
        ctx.stroke();
      }
      ctx.globalAlpha = 1;

      // Particles.
      for (const p of particles) {
        if (p.t < 0) continue;
        const x = p.fromX + (p.toX - p.fromX) * p.t;
        const y = p.fromY + (p.toY - p.fromY) * p.t;
        ctx.beginPath();
        ctx.arc(x, y, 2.4, 0, Math.PI * 2);
        ctx.fillStyle = p.color;
        ctx.fill();
      }

      // Nodes + labels.
      ctx.textBaseline = "middle";
      for (const node of nodes.values()) {
        const isYou = node.kind === "you";
        const r = isYou ? 11 : 6;
        ctx.beginPath();
        ctx.arc(node.x, node.y, r, 0, Math.PI * 2);
        ctx.fillStyle = KIND_COLORS[node.kind] ?? "#94a3b8";
        ctx.fill();
        if (isYou) {
          ctx.beginPath();
          ctx.arc(node.x, node.y, r + 5, 0, Math.PI * 2);
          ctx.strokeStyle = KIND_COLORS.you;
          ctx.lineWidth = 2;
          ctx.stroke();
        }
        const label =
          node.label.length > 26 ? node.label.slice(0, 25) + "\u2026" : node.label;
        ctx.font = isYou
          ? "700 13px ui-monospace, monospace"
          : "400 10px ui-monospace, monospace";
        ctx.fillStyle = isYou ? "#e2e8f0" : "#cbd5e1";
        ctx.fillText(label, node.x + r + 4, node.y);
      }

      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);

    const onClick = (e: MouseEvent) => {
      const rect = canvas.getBoundingClientRect();
      const mx = e.clientX - rect.left;
      const my = e.clientY - rect.top;
      let best: Node | null = null;
      let bestD = 14;
      for (const node of nodes.values()) {
        const d = Math.hypot(node.x - mx, node.y - my);
        if (d < bestD) {
          bestD = d;
          best = node;
        }
      }
      if (best) useStore.getState().setFilter({ text: best.ip });
    };
    canvas.addEventListener("click", onClick);

    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
      canvas.removeEventListener("click", onClick);
    };
  }, []);

  return <canvas ref={canvasRef} className="flow-canvas" />;
}

/** Emit moving dots for new packets on a flow since the last rebuild. */
function spawnParticles(
  f: Flow,
  a: Node,
  b: Node,
  particles: Particle[],
  prevCounts: Map<string, number>
) {
  const prev = prevCounts.get(f.key) ?? f.packets - 1;
  const delta = Math.min(f.packets - prev, 5);
  prevCounts.set(f.key, f.packets);
  if (delta <= 0) return;

  const color = protocolColor(f.protocol);
  for (let i = 0; i < delta; i++) {
    particles.push({
      fromX: a.x,
      fromY: a.y,
      toX: b.x,
      toY: b.y,
      t: -i * 0.15,
      speed: 0.6 + Math.random() * 0.3,
      color,
    });
  }
  if (particles.length > MAX_PARTICLES) {
    particles.splice(0, particles.length - MAX_PARTICLES);
  }
}
