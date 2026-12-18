# 👁️ Wireshrek

A **visual** network traffic flow visualiser — like Wireshark, but the star of the
show is a live, GPU‑accelerated **flow graph** of who is talking to whom. Click any
packet to drill into a Wireshark‑style layer tree and raw bytes.

Built to be **light and fast**: a Rust capture core wrapped in [Tauri](https://tauri.app)
(native webview, no bundled Chromium) with a React + PixiJS frontend.

## Features

- **Live flow visualisation** — endpoints as nodes, conversations as edges, animated
  packets flowing between them (WebGL via PixiJS).
- **Human‑friendly names** — your own IPs show as **You**, LAN devices as **Local …**,
  and public IPs are reverse‑DNS resolved to hostnames in the background.
- **Endpoint classification** — You / Local / Loopback / Multicast / Internet, each colour‑coded.
- **Packet drill‑down** — expandable Ethernet → IP → TCP/UDP → app‑layer tree plus a hex view.
- **Every sort & filter** — by protocol, layer (L3/L4/L7), interface, text (ip/host/port),
  and "Internet only"; sort flows by volume / packets / recency and packets by time / size.
- **Adapter aware** — enumerates and groups **physical**, **virtual**, **VPN/tunnel**
  (utun/tun/wg/ipsec…) and loopback interfaces. Captures VPN tunnel traffic too.

## Tech stack

| Layer | Choice | Why |
| --- | --- | --- |
| Shell | Tauri v2 | Tiny binaries, native webview, cross‑platform |
| Capture | Rust + `pcap` | Same engine as Wireshark (libpcap / Npcap) |
| Dissection | `etherparse` | Fast, zero‑copy L2–L4 parsing |
| Names | `dns-lookup` | Background reverse‑DNS |
| UI | React + TypeScript | Rich, familiar component model |
| Viz | PixiJS (WebGL) | 60fps with thousands of live flows |
| State | Zustand | Minimal, fast store |

## Prerequisites

- **Rust** ≥ 1.77 (`rustc`, `cargo`) — ✅ you have 1.98
- **Node.js ≥ 18** (Tauri v2 CLI + Vite 5 require it).
  Your current Node 16 is end‑of‑life — upgrade first:
  ```sh
  # nvm
  nvm install 20 && nvm use 20
  # or Homebrew
  brew install node@20
  ```
- **Packet capture library**
  - **macOS** — libpcap ships with the OS. Non‑root capture needs access to the
    `/dev/bpf*` devices (install Wireshark's *ChmodBPF* helper, or run with `sudo`).
  - **Linux** — `sudo apt install libpcap-dev`. Grant capture rights without root:
    ```sh
    sudo setcap cap_net_raw,cap_net_admin=eip $(readlink -f ./src-tauri/target/debug/wireshrek)
    ```
  - **Windows** — install [Npcap](https://npcap.com/) (with "WinPcap API‑compatible" mode).

## Run

```sh
npm install        # once (needs Node ≥ 18)
npm run app:dev    # launches Tauri + Vite with hot reload
```

If capture fails to open the device with a permissions error, start the app with
elevated privileges (see the capture‑library notes above).

## Build a release bundle

```sh
npm run app:build
```

Bundles are written under `src-tauri/target/release/bundle/`.

## Project layout

```
src/                     React + PixiJS frontend
  components/
    FlowCanvas.tsx        WebGL flow graph
    PacketList.tsx        Live packet table
    PacketDetail.tsx      Layer tree + hex view
    Toolbar.tsx           Interface picker, controls, filters
  store.ts                Zustand state, flow aggregation, ring buffer
  helpers.ts              Naming, colours, filter/sort selectors
  ipc.ts / types.ts       Tauri bridge + shared types

src-tauri/               Rust backend
  src/
    capture.rs            Capture thread + async reverse-DNS worker
    dissect.rs            Ethernet/IP/TCP/UDP/DNS dissection
    interfaces.rs         Device enumeration + classification
    naming.rs             You / Local / DNS labelling
    model.rs              Serde types shared with the UI
    lib.rs                Tauri commands & wiring
```

## Notes & roadmap

- Application‑layer parsing is currently port‑based (TLS/HTTP/DNS/…); a deeper
  TLS SNI / HTTP header parser is a natural next step.
- Capture uses `immediate_mode`; add BPF capture filters (e.g. `tcp port 443`) next.
- Consider on‑disk `.pcap` export/import for offline analysis.
