//! Made-up traffic, so the views can be explored on a quiet network.

use crate::engine::{App, Engine, Key, Kind, Source};
use crate::net::Iface;
use crate::parse::{self, ICMP, TCP, UDP};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

/// (app, host, protocol, port, round trip ms, rhythm, interface, down rate B/s, up rate B/s)
type Line = (&'static str, &'static str, u8, u16, f32, Beat, &'static str, f64, f64);

#[derive(Clone, Copy)]
enum Beat {
    /// Continuous, gently varying.
    Steady,
    /// Bursts: (period seconds, fraction of it that is busy).
    Burst(f64, f64),
}
use Beat::*;

const LINES: &[Line] = &[
    ("Browser", "cdn.video.example", TCP, 443, 14.0, Burst(7.0, 0.35), "wlan0", 5.2e6, 60e3),
    ("Browser", "www.news.example", TCP, 443, 32.0, Burst(11.0, 0.12), "wlan0", 900e3, 30e3),
    ("Browser", "fonts.static.example", TCP, 443, 9.0, Burst(17.0, 0.06), "wlan0", 300e3, 8e3),
    ("Browser", "old.recipes.example", TCP, 80, 88.0, Burst(13.0, 0.1), "wlan0", 160e3, 6e3),
    ("Music", "stream.music.example", TCP, 443, 21.0, Burst(9.0, 0.2), "wlan0", 700e3, 9e3),
    ("Video call", "relay.meet.example", UDP, 3478, 27.0, Steady, "wlan0", 310e3, 260e3),
    ("Editor", "sync.code.example", TCP, 443, 46.0, Burst(4.0, 0.15), "wg0", 24e3, 40e3),
    ("Terminal", "build.server.example", TCP, 22, 71.0, Burst(2.3, 0.3), "wg0", 12e3, 4e3),
    ("Cloud drive", "upload.drive.example", TCP, 443, 38.0, Burst(16.0, 0.5), "wlan0", 20e3, 1.4e6),
    ("Chat", "gateway.chat.example", TCP, 443, 54.0, Burst(5.0, 0.04), "wlan0", 9e3, 5e3),
    ("Mail", "imap.mail.example", TCP, 993, 63.0, Burst(21.0, 0.05), "wg0", 140e3, 5e3),
    ("Game", "eu.arena.example", UDP, 27015, 19.0, Steady, "wlan0", 42e3, 18e3),
    ("System", "resolver.example", UDP, 53, 4.0, Burst(3.0, 0.08), "wlan0", 3e3, 2e3),
    ("System", "time.example", UDP, 123, 25.0, Burst(16.0, 0.01), "wlan0", 2e3, 2e3),
    ("System", "printer.home.example", UDP, 5353, 1.2, Burst(8.0, 0.03), "wlan0", 4e3, 2e3),
    ("Monitor", "far.probe.example", ICMP, 0, 240.0, Burst(1.0, 0.06), "wlan0", 1.6e3, 1.6e3),
    ("Browser", "localhost", TCP, 3000, 0.1, Burst(6.0, 0.1), "lo", 60e3, 5e3),
    ("Updater", "mirror.packages.example", TCP, 80, 110.0, Burst(29.0, 0.2), "wlan0", 2.4e6, 24e3),
];

pub fn run(engine: Engine) {
    let me: IpAddr = Ipv4Addr::new(192, 0, 2, 10).into();
    let gen = engine.lock().begin(Source { kind: Kind::Demo, ..Default::default() }, [me].into());
    std::thread::spawn(move || {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut t = 0.0f64;
        let mut due = vec![[0.0f64; 2]; LINES.len()];
        loop {
            let ok = engine.with(gen, |s| {
                for (i, &(app, host, proto, port, rtt, beat, dev, down, up)) in LINES.iter().enumerate() {
                    let phase = i as f64 * 0.37;
                    let level = match beat {
                        Steady => 0.8 + 0.2 * (t * 0.7 + phase).sin(),
                        Burst(every, busy) => f64::from(((t / every + phase).fract()) < busy),
                    };
                    let r: IpAddr = Ipv4Addr::new(198, 51, 100, i as u8 + 1).into();
                    let lp = if port == 0 { 0 } else { 40_000 + i as u16 };
                    let via = s.iface(&Iface::new(dev));
                    let r = if dev == "lo" { Ipv4Addr::LOCALHOST.into() } else { r };
                    let key = Key { via, proto, l: me, lp, r, rp: port };
                    for (d, rate) in [down, up].into_iter().enumerate() {
                        due[i][d] += rate * level * 0.05 * (0.5 + rnd());
                        let size = if rate > 100e3 { 1400.0 } else { 200.0 };
                        let n = (due[i][d] / size).floor();
                        if n >= 1.0 {
                            due[i][d] -= n * size;
                            s.learn_name(r, host.into(), true);
                            s.count(key, parse::service(proto, lp, port, &[]), d == 1, (n * size) as u64, n as u64);
                            s.set_app(&key, App { name: app.into(), pid: 0 });
                            s.set_rtt(&key, rtt);
                        }
                    }
                }
            });
            if ok.is_none() {
                return;
            }
            t += 0.05;
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}
