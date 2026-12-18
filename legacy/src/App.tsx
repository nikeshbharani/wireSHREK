import { useEffect } from "react";
import { useStore } from "./store";
import { Toolbar } from "./components/Toolbar";
import { FlowCanvas } from "./components/FlowCanvas";
import { FlowControls, FlowCount, CanvasHint } from "./components/FlowControls";
import { PacketList } from "./components/PacketList";
import { PacketDetail } from "./components/PacketDetail";
import { KIND_COLORS } from "./helpers";

const LEGEND: { kind: keyof typeof KIND_COLORS; label: string }[] = [
  { kind: "you", label: "You" },
  { kind: "local", label: "Local" },
  { kind: "remote", label: "Internet" },
  { kind: "multicast", label: "Multicast" },
  { kind: "loopback", label: "Loopback" },
];

export default function App() {
  const init = useStore((s) => s.init);

  useEffect(() => {
    init();
  }, [init]);

  return (
    <div className="app">
      <Toolbar />
      <div className="workspace">
        <div className="main-col">
          <div className="canvas-wrap">
            <FlowCanvas />
            <CanvasHint />
            <div className="legend">
              {LEGEND.map((l) => (
                <span key={l.kind} className="legend-item">
                  <span
                    className="swatch"
                    style={{ background: KIND_COLORS[l.kind] }}
                  />
                  {l.label}
                </span>
              ))}
            </div>
            <div className="canvas-controls">
              <FlowCount />
              <FlowControls />
            </div>
          </div>
          <PacketList />
        </div>
        <div className="detail-col">
          <PacketDetail />
        </div>
      </div>
    </div>
  );
}
