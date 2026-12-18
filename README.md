<img src="assets/icon.svg" alt="" width="128">

# wireSHREK

*(Yes, Shrek, not Shark. Fewer teeth, bigger ears.)*

See what your computer is saying to the internet, live, in plain words.

![Apps on the left, network connections in the middle, places on the right](docs/1-flow.png)

Lines run from **your apps**, through **the network they use** (Wi-Fi, cable,
VPN), to **the places they talk to**. Each spark is data on the move. Click
anything and it tells you what is going on.

It is a single native program for Linux and macOS. No browser, no account.

## Install

```sh
./install.sh            # adds wireSHREK to your app launcher, no root needed
./install.sh --remove   # takes it away again
```

You need [Rust](https://rustup.rs) 1.92 or newer, and on Linux the libpcap
development files (`libpcap` on Arch, `libpcap-dev` on Debian and Ubuntu).

To try it without installing: `cargo run --release -- --demo` shows made-up
traffic. Leave out `--demo` for your own.

## What you can do

| | |
| --- | --- |
| ![Tour](docs/2-tour.png) | **Learn it in a minute.** The first start builds the picture up one part at a time. |
| ![Explanation](docs/3-click-to-explain.png) | **Click to ask.** Any app, network, line or place explains itself, and warns when traffic is not locked. |
| ![Filters](docs/4-filters.png) | **Filter** by app, place, network, kind, location and direction, or just type. |
| ![Connections](docs/5-connections.png) | **List every connection.** Technical view adds addresses, ports and protocols. |
| ![Packet](docs/6-inside-a-packet.png) | **Look inside a packet,** layer by layer, with what each layer is for. |
| ![Distance](docs/7-distance.png) | **Distance:** how far away each place is, by the time a message takes. |
| ![Timeline](docs/8-timeline.png) | **Timeline:** when things happen. Regular ticks are something checking in by itself. |

Drag the bars at the bottom to go back up to ten minutes, or play in slow motion.

Keys: `1` `2` `3` views, `Space` pause, `L` live, `D` details, `/` find, `Esc` back.

## What it can see

| Source | Shows | Needs |
| --- | --- | --- |
| Live traffic | Which app talks to which place, and how much | Nothing |
| Live traffic, every packet | Also calls, games, name lookups, real place names and packet contents | Your password, once |
| Recording | What is in a `.pcap` or `.pcapng` file, from here or from Wireshark | Nothing |

On Linux, live traffic comes from the kernel's own connection counters. Those do
not cover UDP, so calls, games and some web traffic appear together as "Not
itemised" until you turn on packet capture. On macOS it comes from `nettop`,
which does not count packets, so the number of sparks is estimated from bytes.

**Packet capture** runs in a small separate helper, so the window itself never
holds special rights. On Linux the helper is a copy of the program that only you
can run, in `~/.local/share/wireSHREK`; delete it to withdraw the permission. On
macOS you are given access to the capture devices until the next restart.

## Privacy

Nothing is sent anywhere, except that your own DNS server is asked for the names
of addresses. Start with `--no-dns` to turn that off.

## Why it looks this way

- People who ignore network data mostly say they do not understand it, and are
  put off by too many possibilities ([Schufrin et al., NetVisGame, 2022](https://www.scitepress.org/Papers/2022/107788/107788.pdf),
  41 people surveyed). So plain words come first and technical detail is optional.
- Like that project, it explains traffic with links between points and a parcel
  delivery comparison.
- Sparks all have the same length, because varying it makes speeds hard to compare
  ([Romat et al., INTERACT 2019](https://hugoromat.github.io/AnimatedParticles)).
- The six colours were checked together for colour-blind separation, and names
  always accompany them.

## For developers

`./check.sh [file.pcap]` runs the unit tests, then drives the real interface off
screen: it clicks, types, checks the result and saves pictures to `target/check`.

```
src/main.rs       options and window
src/ui.rs         controls, explanations, tables, tour
src/scene.rs      layouts and motion          src/gl.rs       OpenGL drawing
src/model.rs      traffic log, rewinding      src/words.rs    plain language
src/engine.rs     flows and names             src/net.rs      interfaces
src/sockets.rs    live traffic on Linux       src/nettop.rs   live traffic on macOS
src/packets.rs    capture and recordings      src/parse.rs    protocols
src/demo.rs       made-up traffic             src/offscreen.rs  end-to-end checks
```

`legacy/` is the first version, built on Tauri, and can be deleted.
The bundled fonts are Adwaita Sans and Mono, under the licence in `assets/`.
