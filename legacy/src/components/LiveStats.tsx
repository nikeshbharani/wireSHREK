import { useStore } from "../store";
import { humanBytes } from "../helpers";

/**
 * Live counters live in their own component so the Toolbar (which owns the
 * filter dropdowns) doesn't re-render on every packet — otherwise open native
 * <select> popups would snap shut.
 */
export function LiveStats() {
  const running = useStore((s) => s.running);
  const totalPackets = useStore((s) => s.totalPackets);
  const totalBytes = useStore((s) => s.totalBytes);

  return (
    <div className="stats">
      <span className={`dot${running ? " live" : ""}`} />
      <span>{totalPackets.toLocaleString()} pkts</span>
      <span>{humanBytes(totalBytes)}</span>
    </div>
  );
}
