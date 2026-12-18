import { useStore } from "../store";

/** Flow-sort dropdown, isolated so it isn't torn down on packet flux. */
export function FlowControls() {
  const flowSort = useStore((s) => s.flowSort);
  const setFlowSort = useStore((s) => s.setFlowSort);
  return (
    <select
      value={flowSort}
      onChange={(e) => setFlowSort(e.target.value as never)}
      title="Sort flows"
    >
      <option value="bytes">By volume</option>
      <option value="packets">By packets</option>
      <option value="recent">By recency</option>
    </select>
  );
}

/** Live flow count, kept separate so it can update without affecting the select. */
export function FlowCount() {
  const count = useStore((s) => s.flows.size);
  return <span className="flow-count">{count} flows</span>;
}

/** Centered hint shown until live flows exist. The boolean selector only flips
 *  once (0 -> >0), so this doesn't re-render on every packet. */
export function CanvasHint() {
  const running = useStore((s) => s.running);
  const hasFlows = useStore((s) => s.flows.size > 0);
  if (running && hasFlows) return null;
  return (
    <div className="canvas-hint">
      {running
        ? "Waiting for traffic…"
        : "Pick an interface and press Start to visualise live traffic."}
    </div>
  );
}
