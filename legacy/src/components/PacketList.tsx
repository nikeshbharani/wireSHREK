import { useMemo, useRef, useState } from "react";
import { useStore } from "../store";
import {
  displayName,
  formatTime,
  humanBytes,
  protocolColor,
  selectPackets,
} from "../helpers";

/** Cap rendered rows so the list stays smooth under load. */
const MAX_ROWS = 300;

/**
 * Wrapper owns the header (and its sort <select>). It subscribes only to the
 * sort value — never to the packet stream — so the dropdown isn't torn down
 * while packets pour in. The row body lives in its own component below.
 */
export function PacketList() {
  const sort = useStore((s) => s.packetSort);
  const setPacketSort = useStore((s) => s.setPacketSort);

  return (
    <div className="packet-list">
      <div className="packet-row header">
        <span className="col-time">Time</span>
        <span className="col-src">Source</span>
        <span className="col-dst">Destination</span>
        <span className="col-proto">Proto</span>
        <span className="col-len">Len</span>
        <span className="col-info">Info</span>
        <span className="col-sort">
          <select
            value={sort}
            onChange={(e) => setPacketSort(e.target.value as never)}
            title="Sort packets"
          >
            <option value="time-desc">Newest</option>
            <option value="time-asc">Oldest</option>
            <option value="size-desc">Largest</option>
            <option value="size-asc">Smallest</option>
          </select>
        </span>
      </div>
      <PacketRows />
    </div>
  );
}

/** The scrolling body — this is what re-renders as packets arrive. */
function PacketRows() {
  const packets = useStore((s) => s.packets);
  const filters = useStore((s) => s.filters);
  const sort = useStore((s) => s.packetSort);
  const names = useStore((s) => s.names);
  const selectedId = useStore((s) => s.selectedPacketId);
  const selectPacket = useStore((s) => s.selectPacket);

  const scrollRef = useRef<HTMLDivElement>(null);
  // "Following" means anchored at the top (newest-first); scrolling away
  // freezes the visible rows so older packets can be read without the list
  // yanking under the cursor.
  const [following, setFollowing] = useState(true);

  const liveRows = useMemo(
    () => selectPackets(packets, filters, sort).slice(0, MAX_ROWS),
    [packets, filters, sort]
  );

  // Snapshot the rows the moment the user scrolls away, and hold them frozen.
  const frozenRef = useRef(liveRows);
  if (following) frozenRef.current = liveRows;
  const rows = following ? liveRows : frozenRef.current;

  const onScroll = () => {
    const el = scrollRef.current;
    if (el) setFollowing(el.scrollTop <= 8);
  };

  const resume = () => {
    scrollRef.current?.scrollTo({ top: 0 });
    setFollowing(true);
  };

  return (
    <div className="packet-scroll" ref={scrollRef} onScroll={onScroll}>
      {!following && (
        <button className="follow-banner" onClick={resume}>
          Paused — capture continues. Click or scroll to top to resume live.
        </button>
      )}
      {rows.map((p) => {
        const src = displayName(p.src.ip, p.src.name, p.src.kind, names);
        const dst = displayName(p.dst.ip, p.dst.name, p.dst.kind, names);
        return (
          <div
            key={p.id}
            className={`packet-row${selectedId === p.id ? " selected" : ""}`}
            onClick={() => selectPacket(p.id)}
          >
            <span className="col-time">{formatTime(p.ts_ms)}</span>
            <span className="col-src" title={p.src.ip}>
              {p.outbound ? "\u2191 " : ""}
              {src}
              {p.src.port ? `:${p.src.port}` : ""}
            </span>
            <span className="col-dst" title={p.dst.ip}>
              {dst}
              {p.dst.port ? `:${p.dst.port}` : ""}
            </span>
            <span className="col-proto" style={{ color: protocolColor(p.protocol) }}>
              {p.protocol}
            </span>
            <span className="col-len">{humanBytes(p.len)}</span>
            <span className="col-info" title={p.info}>
              {p.info}
            </span>
            <span className="col-sort" />
          </div>
        );
      })}
      {rows.length === 0 && (
        <div className="empty-hint">
          No packets match. Start a capture or relax the filters.
        </div>
      )}
    </div>
  );
}
