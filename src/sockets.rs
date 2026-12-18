//! Per-connection traffic from the Linux kernel's own socket counters
//! (NETLINK_SOCK_DIAG). Needs no privileges, and tells us which app owns what.

use crate::engine::{App, Engine, Key};
use crate::net::{self, Iface};
use crate::parse::{self, TCP, UDP};
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(100);

struct Sock {
    key: Key,
    inode: u32,
    uid: u32,
    /// (bytes sent, bytes received, segments out, segments in, rtt ms)
    tcp: Option<(u64, u64, u32, u32, f32)>,
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4).map_or(0, |s| u32::from_ne_bytes(s.try_into().unwrap()))
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    b.get(o..o + 8).map_or(0, |s| u64::from_ne_bytes(s.try_into().unwrap()))
}

struct Netlink(OwnedFd);

impl Netlink {
    fn open() -> io::Result<Self> {
        const NETLINK_SOCK_DIAG: i32 = 4;
        let fd = unsafe {
            libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, NETLINK_SOCK_DIAG)
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let nl = Netlink(unsafe { OwnedFd::from_raw_fd(fd) });
        let tv = libc::timeval { tv_sec: 2, tv_usec: 0 };
        unsafe {
            libc::setsockopt(
                fd, libc::SOL_SOCKET, libc::SO_RCVTIMEO,
                &tv as *const _ as *const _, std::mem::size_of_val(&tv) as u32,
            );
        }
        Ok(nl)
    }

    fn dump(&self, family: u8, proto: u8, out: &mut Vec<Sock>) -> io::Result<()> {
        // nlmsghdr (16 bytes) followed by inet_diag_req_v2 (56 bytes).
        let mut req = [0u8; 72];
        req[0..4].copy_from_slice(&72u32.to_ne_bytes());
        req[4..6].copy_from_slice(&20u16.to_ne_bytes()); // SOCK_DIAG_BY_FAMILY
        req[6..8].copy_from_slice(&0x301u16.to_ne_bytes()); // REQUEST | DUMP
        req[16] = family;
        req[17] = proto;
        req[18] = 1 << 1; // ask for INET_DIAG_INFO
        req[20..24].copy_from_slice(&u32::MAX.to_ne_bytes()); // every state
        let fd = self.0.as_raw_fd();
        if unsafe { libc::send(fd, req.as_ptr().cast(), req.len(), 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut m = &buf[..n as usize];
            while m.len() >= 16 {
                let len = u32_at(m, 0) as usize;
                if len < 16 || len > m.len() {
                    break;
                }
                match u16::from_ne_bytes([m[4], m[5]]) {
                    3 => return Ok(()), // NLMSG_DONE
                    2 => return Err(io::Error::from_raw_os_error(-(u32_at(m, 16) as i32))),
                    _ => out.extend(decode(&m[16..len], proto)),
                }
                m = &m[((len + 3) & !3).min(m.len())..];
            }
        }
    }
}

/// Decode one inet_diag_msg (72 bytes) and its attributes.
fn decode(b: &[u8], proto: u8) -> Option<Sock> {
    if b.len() < 72 {
        return None;
    }
    let addr = |o: usize| -> IpAddr {
        if b[0] == libc::AF_INET as u8 {
            Ipv4Addr::new(b[o], b[o + 1], b[o + 2], b[o + 3]).into()
        } else {
            let a: [u8; 16] = b[o..o + 16].try_into().unwrap();
            Ipv6Addr::from(a).to_canonical()
        }
    };
    let port = |o: usize| u16::from_be_bytes([b[o], b[o + 1]]);
    let key = Key { via: 0, proto, l: addr(8), lp: port(4), r: addr(24), rp: port(6) };
    let mut s = Sock { key, uid: u32_at(b, 64), inode: u32_at(b, 68), tcp: None };
    let mut a = &b[72..];
    while a.len() >= 4 {
        let len = u16::from_ne_bytes([a[0], a[1]]) as usize;
        if len < 4 || len > a.len() {
            break;
        }
        if u16::from_ne_bytes([a[2], a[3]]) == 2 && proto == TCP {
            // struct tcp_info; bytes_sent only exists on newer kernels.
            let i = &a[4..len];
            let sent = if i.len() >= 208 { u64_at(i, 200) } else { u64_at(i, 120) };
            s.tcp = Some((sent, u64_at(i, 128), u32_at(i, 136), u32_at(i, 140), u32_at(i, 68) as f32 / 1000.0));
        }
        a = &a[((len + 3) & !3).min(a.len())..];
    }
    Some(s)
}

/// Maps socket inodes to the app holding them, by scanning /proc.
struct Apps {
    by_inode: HashMap<u32, App>,
    /// Inodes we could not place, with how many scans have tried.
    missing: HashMap<u32, u8>,
    scanned: Instant,
    users: HashMap<u32, String>,
}

impl Apps {
    fn new() -> Self {
        let users = std::fs::read_to_string("/etc/passwd")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut f = l.split(':');
                let name = f.next()?.to_string();
                Some((f.nth(1)?.parse().ok()?, name))
            })
            .collect();
        Apps {
            by_inode: HashMap::new(),
            missing: HashMap::new(),
            scanned: Instant::now() - Duration::from_secs(60),
            users,
        }
    }

    fn refresh(&mut self, live: &HashSet<u32>) {
        self.by_inode.retain(|i, _| live.contains(i));
        self.missing.retain(|i, _| live.contains(i));
        let unknown = live.iter().any(|i| !self.by_inode.contains_key(i) && self.missing.get(i).is_none_or(|n| *n < 3));
        if !unknown || self.scanned.elapsed() < Duration::from_millis(90) {
            return;
        }
        self.scanned = Instant::now();
        for p in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = p.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else { continue };
            let mut app = None;
            for fd in fds.flatten() {
                let Ok(t) = std::fs::read_link(fd.path()) else { continue };
                let Some(inode) = t
                    .to_str()
                    .and_then(|s| s.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok())
                else { continue };
                if live.contains(&inode) {
                    let app = app.get_or_insert_with(|| App { name: app_name(pid), pid });
                    self.by_inode.insert(inode, app.clone());
                }
            }
        }
        for i in live.iter().filter(|i| !self.by_inode.contains_key(i)) {
            *self.missing.entry(*i).or_default() += 1;
        }
    }

    fn get(&self, s: &Sock) -> Option<App> {
        if s.inode == 0 {
            return None; // closing; no owner any more
        }
        self.by_inode.get(&s.inode).cloned().or_else(|| {
            // Another user's process: we may see the socket but not the program.
            if s.uid == unsafe { libc::getuid() } {
                return None;
            }
            let user = self.users.get(&s.uid)?;
            let name = if s.uid == 0 { "System service".into() } else { format!("{user} (service)") };
            Some(App { name, pid: 0 })
        })
    }
}

fn app_name(pid: u32) -> String {
    let read = |f: &str| std::fs::read(format!("/proc/{pid}/{f}")).unwrap_or_default();
    let comm = String::from_utf8_lossy(&read("comm")).trim().to_string();
    let cmd = read("cmdline");
    let base = |b: &[u8]| {
        let s = String::from_utf8_lossy(b).into_owned();
        s.rsplit('/').next().unwrap_or("").to_string()
    };
    let args: Vec<&[u8]> = cmd.split(|&c| c == 0).filter(|a| !a.is_empty()).collect();
    let exe = args.first().map(|a| base(a)).unwrap_or_default();
    // For interpreters the script is more telling than the interpreter.
    if exe.starts_with("python") || matches!(exe.as_str(), "node" | "ruby" | "perl" | "java") {
        if let Some(s) = args.get(1).filter(|a| a[0] != b'-') {
            return format!("{} ({exe})", base(s));
        }
        return exe;
    }
    if comm.is_empty() { format!("pid {pid}") } else { comm }
}

fn skip(k: &Key) -> bool {
    // Both ends of a local connection are ours; keep just the client's side.
    k.r.is_unspecified() || ((k.r.is_loopback() || k.l == k.r) && k.lp < k.rp)
}

/// The link that carries traffic to the internet, and its (received, sent) bytes.
fn main_link() -> (String, u64, u64) {
    let dev = std::fs::read_to_string("/proc/net/dev").unwrap_or_default();
    let routed: Vec<String> = std::fs::read_to_string("/proc/net/route")
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let name = f.next()?;
            (f.next()? == "00000000").then(|| name.to_string())
        })
        .collect();
    let main = routed.into_iter().next().unwrap_or_default();
    for l in dev.lines() {
        let Some((name, rest)) = l.split_once(':') else { continue };
        if name.trim() == main {
            let v: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() > 8 {
                return (main, v[0], v[8]);
            }
        }
    }
    (main, 0, 0)
}

/// Poll the kernel until source `gen` ends. With `count` the counters are the
/// traffic source; without it they only label flows seen by packet capture.
pub fn run(engine: Engine, gen: u64, count: bool) {
    let fail = |e: io::Error| {
        if count {
            engine.with(gen, |s| {
                s.patch_source(|s| s.error = Some(format!("Could not read connections from the kernel: {e}")))
            });
        }
    };
    let nl = match Netlink::open() {
        Ok(n) => n,
        Err(e) => return fail(e),
    };
    let mut apps = Apps::new();
    let mut seen: HashMap<(Key, u32), (u64, u64, u32, u32)> = HashMap::new();
    let mut first = true;
    let mut link = main_link();
    let (mut owners, mut owners_at) = (net::addresses(), Instant::now());
    // Bytes that link carried beyond our TCP flows: [down, up], per window.
    let (mut extra, mut tcp_bytes, mut polls) = ([0i64; 2], [0i64; 2], 0);
    loop {
        let started = Instant::now();
        if owners_at.elapsed() > Duration::from_secs(3) {
            (owners, owners_at) = (net::addresses(), Instant::now());
        }
        let mut socks = vec![];
        for (fam, proto) in [(libc::AF_INET, TCP), (libc::AF_INET6, TCP), (libc::AF_INET, UDP), (libc::AF_INET6, UDP)] {
            if let Err(e) = nl.dump(fam as u8, proto, &mut socks) {
                // UDP diagnostics are an optional kernel module.
                if proto == TCP && fam == libc::AF_INET {
                    return fail(e);
                }
            }
        }
        apps.refresh(&socks.iter().map(|s| s.inode).filter(|&i| i != 0).collect());

        let mut ports = HashMap::new();
        let mut deltas = vec![];
        let mut now = HashMap::new();
        for s in &socks {
            let app = apps.get(s);
            if let Some(a) = &app {
                ports.insert((s.key.proto, s.key.lp), a.clone());
            }
            let Some((tx, rx, so, si, rtt)) = s.tcp.filter(|_| !skip(&s.key) && s.inode != 0) else { continue };
            let cur = (tx, rx, so, si);
            // Connections that predate us start from where they are now.
            let old = seen.get(&(s.key, s.inode)).copied().unwrap_or(if first { cur } else { (0, 0, 0, 0) });
            now.insert((s.key, s.inode), cur);
            deltas.push((
                s.key, app, rtt,
                (tx.saturating_sub(old.0), so.saturating_sub(old.2)),
                (rx.saturating_sub(old.1), si.saturating_sub(old.3)),
            ));
        }
        seen = now;
        first = false;

        let ok = engine.with(gen, |st| {
            st.set_ports(ports);
            st.locals = owners.keys().copied().collect();
            for (mut key, app, rtt, up, down) in deltas {
                let dev = owners.get(&key.l).map_or("unknown", String::as_str);
                key.via = st.iface(&Iface::new(dev));
                let on_main = dev == link.0;
                if count {
                    for (dir, (bytes, pkts)) in [(true, up), (false, down)] {
                        if bytes > 0 || pkts > 0 {
                            st.count(key, parse::service(TCP, key.lp, key.rp, &[]), dir, bytes, pkts.max(1) as u64);
                            if on_main {
                                tcp_bytes[dir as usize] += (bytes + pkts as u64 * 66) as i64;
                            }
                        }
                    }
                }
                st.set_rtt(&key, rtt);
                if let Some(a) = app {
                    st.set_app(&key, a);
                }
            }
            if count {
                // The kernel keeps no per-socket counters for UDP, so show what
                // TCP does not explain as one honest "everything else" stream.
                let t = main_link();
                if t.0 == link.0 {
                    extra[0] += t.1.saturating_sub(link.1) as i64;
                    extra[1] += t.2.saturating_sub(link.2) as i64;
                }
                link = t;
                polls += 1;
                if polls == 10 {
                    polls = 0;
                    for dir in [0, 1] {
                        let rest = extra[dir] - tcp_bytes[dir];
                        if rest > 600 && rest > tcp_bytes[dir] / 5 {
                            let key = Key {
                                via: st.iface(&Iface::new(&link.0)), proto: 0, l: Ipv4Addr::UNSPECIFIED.into(), lp: 0,
                                r: Ipv4Addr::UNSPECIFIED.into(), rp: 0,
                            };
                            let n = (rest as u64 / 1200).max(1);
                            st.count(key, ("Other", parse::DATAGRAM), dir == 1, rest as u64, n);
                            st.set_app(&key, App { name: "Other traffic".into(), pid: 0 });
                        }
                        (extra[dir], tcp_bytes[dir]) = (0, 0);
                    }
                }
            }
        });
        if ok.is_none() {
            return;
        }
        // Labelling alone does not need to be as quick.
        let every = if count { POLL } else { POLL * 2 };
        std::thread::sleep(every.saturating_sub(started.elapsed()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn kernel_counts_a_real_connection() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (mut s, _) = l.accept().unwrap();
        c.write_all(&[1; 5000]).unwrap();
        s.read_exact(&mut [0; 5000]).unwrap();
        let mut socks = vec![];
        Netlink::open().unwrap().dump(libc::AF_INET as u8, TCP, &mut socks).unwrap();
        let port = c.local_addr().unwrap().port();
        let me = socks.iter().find(|x| x.key.lp == port).expect("our socket");
        let t = me.tcp.unwrap();
        assert!(t.0 == 5000 && t.2 > 0 && t.4 > 0.0, "{t:?}");
        let mut apps = Apps::new();
        apps.refresh(&[me.inode].into());
        assert_eq!(apps.get(me).unwrap().pid, std::process::id());
    }
}
