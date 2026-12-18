//! Per-connection traffic on macOS, from the system's own `nettop`. Like the
//! socket counters on Linux, this needs no special rights.

use crate::engine::{App, Engine, Key};
use crate::net::{self, Iface};
use crate::parse::{self, TCP, UDP};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Debug, PartialEq)]
enum Row {
    /// The header, which starts every sample.
    Start,
    App(App),
    Conn { proto: u8, l: (IpAddr, u16), r: (IpAddr, u16), down: u64, up: u64 },
}

/// `1.2.3.4:443`, or for IPv6 `fe80::1%en0.443`.
fn endpoint(s: &str, v6: bool) -> Option<(IpAddr, u16)> {
    let (a, p) = s.rsplit_once(if v6 { '.' } else { ':' })?;
    let port = if p == "*" { 0 } else { p.parse().ok()? };
    let a = a.split('%').next()?;
    let ip = match (a, v6) {
        ("*", false) => Ipv4Addr::UNSPECIFIED.into(),
        ("*", true) => Ipv6Addr::UNSPECIFIED.into(),
        _ => a.parse().ok()?,
    };
    Some((ip, port))
}

/// One line of `nettop -L 0 -x -n -J bytes_in,bytes_out`.
fn row(line: &str) -> Option<Row> {
    let f: Vec<&str> = line.trim_end().trim_end_matches(',').split(',').collect();
    if f.len() < 3 {
        return None;
    }
    let n = f.len();
    if f[n - 2] == "bytes_in" {
        return Some(Row::Start);
    }
    let name = f[..n - 2].join(",");
    if let Some((kind, ends)) = name.split_once(' ') {
        let proto = match kind {
            "tcp4" | "tcp6" => Some(TCP),
            "udp4" | "udp6" => Some(UDP),
            _ => None,
        };
        if let (Some(proto), Some((l, r))) = (proto, ends.split_once("<->")) {
            let v6 = kind.ends_with('6');
            let num = |s: &str| s.trim().parse().unwrap_or(0);
            return Some(Row::Conn { proto, l: endpoint(l, v6)?, r: endpoint(r, v6)?, down: num(f[n - 2]), up: num(f[n - 1]) });
        }
    }
    let (app, pid) = name.rsplit_once('.')?;
    Some(Row::App(App { name: app.into(), pid: pid.parse().ok()? }))
}

/// With `count` the counters are the traffic source; without it they only label
/// flows seen by packet capture.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn run(engine: Engine, gen: u64, count: bool) {
    use std::io::{BufRead, BufReader};
    let fail = |e: String| {
        if count {
            engine.with(gen, |s| s.patch_source(|s| s.error = Some(format!("Could not read connections: {e}"))));
        }
    };
    let child = std::process::Command::new("/usr/bin/nettop")
        .args(["-L", "0", "-s", "1", "-x", "-n", "-J", "bytes_in,bytes_out"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return fail(e.to_string()),
    };
    let mut seen: HashMap<Key, (u64, u64)> = HashMap::new();
    let mut now: HashMap<Key, (u64, u64)> = HashMap::new();
    let mut ports: HashMap<(u8, u16), App> = HashMap::new();
    let (mut app, mut samples) = (None, 0);
    let mut owners = net::addresses();
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        match row(&line) {
            Some(Row::Start) => {
                samples += 1;
                seen = std::mem::take(&mut now);
                owners = net::addresses();
                let p = std::mem::take(&mut ports);
                let alive = engine.with(gen, |s| {
                    s.locals = owners.keys().copied().collect();
                    s.set_ports(p);
                });
                if alive.is_none() {
                    break;
                }
            }
            Some(Row::App(a)) => app = Some(a),
            Some(Row::Conn { proto, l, r, down, up }) => {
                let Some(app) = app.clone() else { continue };
                ports.insert((proto, l.1), app.clone());
                let same = r.0.is_loopback() || r.0 == l.0;
                if !count || r.0.is_unspecified() || (same && l.1 < r.1) {
                    continue;
                }
                let dev = owners.get(&l.0).map_or("unknown", String::as_str);
                let alive = engine.with(gen, |s| {
                    let key = Key { via: s.iface(&Iface::new(dev)), proto, l: l.0, lp: l.1, r: r.0, rp: r.1 };
                    // Connections that predate us start from where they are now.
                    let old = seen.get(&key).copied().unwrap_or(if samples < 2 { (down, up) } else { (0, 0) });
                    now.insert(key, (down, up));
                    for (dir, n) in [(false, down.saturating_sub(old.0)), (true, up.saturating_sub(old.1))] {
                        if n > 0 {
                            // nettop has no packet counts; estimate from full-size packets.
                            s.count(key, parse::service(proto, l.1, r.1, &[]), dir, n, n.div_ceil(1400));
                        }
                    }
                    s.set_app(&key, app);
                });
                if alive.is_none() {
                    break;
                }
            }
            None => {}
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    fail("nettop ended".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nettop_rows() {
        assert_eq!(row(",bytes_in,bytes_out,"), Some(Row::Start));
        assert_eq!(row("Google Chrome H.512,1200,340,"), Some(Row::App(App { name: "Google Chrome H".into(), pid: 512 })));
        assert_eq!(
            row("tcp4 192.168.1.5:50432<->140.82.112.3:443,1000,20,"),
            Some(Row::Conn {
                proto: TCP, l: ("192.168.1.5".parse().unwrap(), 50432), r: ("140.82.112.3".parse().unwrap(), 443), down: 1000, up: 20
            })
        );
        assert_eq!(
            row("udp6 fe80::1%en0.5353<->*.*,9,8,"),
            Some(Row::Conn { proto: UDP, l: ("fe80::1".parse().unwrap(), 5353), r: ("::".parse().unwrap(), 0), down: 9, up: 8 })
        );
        assert_eq!(row("garbage"), None);
    }
}
