import { useState } from "react";
import { useStore } from "../store";
import { displayName, humanBytes, formatTime } from "../helpers";

export function PacketDetail() {
  const packet = useStore((s) => s.selectedPacket);
  const names = useStore((s) => s.names);

  if (!packet) {
    return (
      <div className="detail empty">
        <p>Select a packet to inspect its layers.</p>
      </div>
    );
  }

  const src = displayName(packet.src.ip, packet.src.name, packet.src.kind, names);
  const dst = displayName(packet.dst.ip, packet.dst.name, packet.dst.kind, names);

  return (
    <div className="detail">
      <div className="detail-head">
        <div className="detail-title">
          Packet #{packet.id} · {packet.protocol}
        </div>
        <div className="detail-sub">
          {formatTime(packet.ts_ms)} · {packet.iface} ·{" "}
          {humanBytes(packet.len)}
        </div>
        <div className="detail-endpoints">
          <span className={`badge kind-${packet.src.kind}`}>{src}</span>
          <span className="arrow">→</span>
          <span className={`badge kind-${packet.dst.kind}`}>{dst}</span>
        </div>
      </div>

      <div className="layer-tree">
        {packet.layers.map((layer, i) => (
          <LayerSection
            key={i}
            title={layer.title}
            fields={layer.fields}
            defaultOpen={i >= packet.layers.length - 2}
          />
        ))}
      </div>

      <div className="hex-view">
        <div className="hex-title">Bytes (first {packet.hex_preview.split(" ").length})</div>
        <pre>{formatHex(packet.hex_preview)}</pre>
      </div>
    </div>
  );
}

function LayerSection({
  title,
  fields,
  defaultOpen,
}: {
  title: string;
  fields: { name: string; value: string }[];
  defaultOpen: boolean;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div className="layer-section">
      <button className="layer-header" onClick={() => setOpen((o) => !o)}>
        <span className="chevron">{open ? "\u25be" : "\u25b8"}</span>
        {title}
      </button>
      {open && fields.length > 0 && (
        <div className="layer-fields">
          {fields.map((f, i) => (
            <div className="field-row" key={i}>
              <span className="field-name">{f.name}</span>
              <span className="field-value">{f.value}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/** Group hex bytes into rows of 16 for readability. */
function formatHex(hex: string): string {
  const bytes = hex.split(" ").filter(Boolean);
  const lines: string[] = [];
  for (let i = 0; i < bytes.length; i += 16) {
    const offset = i.toString(16).padStart(4, "0");
    lines.push(`${offset}  ${bytes.slice(i, i + 16).join(" ")}`);
  }
  return lines.join("\n");
}
