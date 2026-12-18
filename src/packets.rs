//! Full packet capture, and playback of saved captures.
//!
//! Reading raw traffic needs permission, so it happens in a separate helper
//! process: this same program started as `--capture-helper`, which does nothing
//! but copy packets to its output. The window itself never holds that right.

use crate::engine::{private, Engine, Kind, RawRef, Source, TICK_MS};
use crate::net::{self, Iface};
use crate::parse::{self, Parsed};
use pcap::Capture;
use std::collections::{HashMap, HashSet};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_FILE_PACKETS: usize = 3_000_000;
/// Changes whenever the helper's output does, so an old copy is noticed.
const MAGIC: &[u8; 8] = b"WSHREK01";
const MAX_FRAME: u32 = 1 << 18;

const BEAT: u8 = 0;
const IFACE: u8 = 1;
const PACKET: u8 = 2;
const TROUBLE: u8 = 3;
const DROPS: u8 = 4;

// ---- The helper process ---------------------------------------------------------

type Out = Arc<Mutex<BufWriter<io::Stdout>>>;

fn text(kind: u8, idx: u16, s: &str) -> Vec<u8> {
    let mut b = vec![kind];
    b.extend(idx.to_le_bytes());
    b.extend((s.len() as u16).to_le_bytes());
    b.extend(s.as_bytes());
    b
}

/// Entry point of the helper. Ends when its output is closed.
pub fn helper() {
    let out: Out = Arc::new(Mutex::new(BufWriter::with_capacity(1 << 18, io::stdout())));
    let say = |b: &[u8]| out.lock().unwrap().write_all(b);
    if say(MAGIC).is_err() {
        return;
    }
    let open: Arc<Mutex<HashSet<String>>> = Default::default();
    let drops: Arc<Mutex<HashMap<u16, u64>>> = Default::default();
    let (mut next, mut turn) = (0u16, 0u32);
    let mut failed: HashSet<String> = HashSet::new();
    loop {
        // Look for new interfaces now and then, such as a VPN being switched on.
        if turn % 100 == 0 {
            for dev in net::watchable() {
                if open.lock().unwrap().contains(&dev) || failed.contains(&dev) {
                    continue;
                }
                let cap = Capture::from_device(dev.as_str())
                    .and_then(|c| c.immediate_mode(true).snaplen(65_535).buffer_size(8 << 20).timeout(50).open());
                let mut cap = match cap {
                    Ok(c) => c,
                    Err(e) => {
                        failed.insert(dev.clone());
                        let _ = say(&text(TROUBLE, 0, &format!("{dev}: {e}")));
                        continue;
                    }
                };
                let (idx, lt) = (next, cap.get_datalink().0);
                next += 1;
                let mut b = text(IFACE, idx, &dev);
                b.extend(lt.to_le_bytes());
                let _ = say(&b);
                open.lock().unwrap().insert(dev.clone());
                let (out, open, drops) = (out.clone(), open.clone(), drops.clone());
                std::thread::spawn(move || {
                    let mut seen = 0u32;
                    loop {
                        match cap.next_packet() {
                            Ok(p) => {
                                let mut h = [0u8; 19];
                                h[0] = PACKET;
                                h[1..3].copy_from_slice(&idx.to_le_bytes());
                                h[3..11].copy_from_slice(&stamp(p.header).to_le_bytes());
                                h[11..15].copy_from_slice(&p.header.len.to_le_bytes());
                                h[15..19].copy_from_slice(&(p.data.len() as u32).to_le_bytes());
                                let mut o = out.lock().unwrap();
                                if o.write_all(&h).and_then(|_| o.write_all(p.data)).is_err() {
                                    std::process::exit(0);
                                }
                            }
                            Err(pcap::Error::TimeoutExpired) => {}
                            Err(_) => break, // the interface went away
                        }
                        seen += 1;
                        if seen % 256 == 0 {
                            if let Ok(s) = cap.stats() {
                                drops.lock().unwrap().insert(idx, s.dropped as u64);
                            }
                        }
                    }
                    open.lock().unwrap().remove(&dev);
                });
            }
        }
        turn += 1;
        std::thread::sleep(Duration::from_millis(25));
        let mut b = vec![];
        if turn % 20 == 0 {
            b.push(DROPS);
            b.extend(drops.lock().unwrap().values().sum::<u64>().to_le_bytes());
        }
        b.push(BEAT);
        let mut o = out.lock().unwrap();
        if o.write_all(&b).and_then(|_| o.flush()).is_err() {
            std::process::exit(0); // the window has gone
        }
    }
}

// ---- Permission -------------------------------------------------------------------

/// Our own copy of the program, which is the one that gets the permission.
/// Keeping it apart means updates and rebuilds do not lose it.
fn helper_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
    Some(base.join("wireSHREK").join("capture-helper"))
}

/// Does this program itself already have the right?
fn self_permitted() -> bool {
    if cfg!(target_os = "macos") {
        return std::fs::File::open("/dev/bpf0").map_or_else(|e| e.raw_os_error() == Some(libc::EBUSY), |_| true);
    }
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("CapEff:"))
        .and_then(|h| u64::from_str_radix(h.trim(), 16).ok())
        .is_some_and(|caps| caps & (1 << 13) != 0) // CAP_NET_RAW
}

/// Does that file carry the capture capability?
#[cfg(target_os = "linux")]
fn file_permitted(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    let mut v = [0u8; 24];
    let n = unsafe { libc::getxattr(c.as_ptr(), c"security.capability".as_ptr(), v.as_mut_ptr().cast(), v.len()) };
    // struct vfs_cap_data: magic, then the low word of the permitted set.
    n >= 8 && u32::from_le_bytes(v[4..8].try_into().unwrap()) & (1 << 13) != 0
}
#[cfg(not(target_os = "linux"))]
fn file_permitted(_: &Path) -> bool {
    false
}

fn helper_exe() -> Option<PathBuf> {
    if self_permitted() {
        return std::env::current_exe().ok();
    }
    helper_path().filter(|p| file_permitted(p))
}

pub fn permitted() -> bool {
    helper_exe().is_some()
}

/// Ask for the password, through the system's own prompt, and allow capture.
#[cfg(not(target_os = "macos"))]
pub fn unlock() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let to = helper_path().ok_or("Could not find your home folder.")?;
    let fail = |e: io::Error| format!("Could not set up the capture helper: {e}");
    std::fs::create_dir_all(to.parent().unwrap()).map_err(fail)?;
    let tmp = to.with_extension("new");
    std::fs::copy(std::env::current_exe().map_err(fail)?, &tmp).map_err(fail)?;
    // Only you may run it: whoever can, can read this computer's traffic.
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    std::fs::rename(&tmp, &to).map_err(fail)?;
    let manual = format!("sudo setcap cap_net_raw=ep '{}'", to.display());
    let out = Command::new("pkexec")
        .args(["setcap", "cap_net_raw=ep"])
        .arg(&to)
        .stdin(Stdio::null())
        .output()
        .map_err(|_| format!("No password prompt is available. Run this in a terminal, then try again: {manual}"))?;
    match out.status.code() {
        Some(0) if permitted() => Ok(()),
        Some(0) => Err("The permission did not take effect. Your home folder may be on a disk that does not allow it.".into()),
        Some(126) => Err("Permission was not given, so nothing changed.".into()),
        _ => Err(format!("That did not work. Run this in a terminal, then try again: {manual}")),
    }
}

/// On macOS, packets come from /dev/bpf*. Hand those to you until the next restart.
#[cfg(target_os = "macos")]
pub fn unlock() -> Result<(), String> {
    let script = format!("do shell script \"chown {} /dev/bpf*\" with administrator privileges", unsafe { libc::getuid() });
    let out = Command::new("/usr/bin/osascript").args(["-e", &script]).output().map_err(|e| e.to_string())?;
    if out.status.success() && permitted() {
        Ok(())
    } else if String::from_utf8_lossy(&out.stderr).contains("-128") {
        Err("Permission was not given, so nothing changed.".into())
    } else {
        Err(format!("That did not work: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

// ---- Live capture -------------------------------------------------------------------

struct Input<R>(R);
impl<R: Read> Input<R> {
    fn n<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }
    fn text(&mut self) -> io::Result<(u16, String)> {
        let idx = u16::from_le_bytes(self.n()?);
        let mut b = vec![0; u16::from_le_bytes(self.n()?) as usize];
        self.0.read_exact(&mut b)?;
        Ok((idx, String::from_utf8_lossy(&b).into_owned()))
    }
}

pub fn live(engine: Engine) -> Result<(), String> {
    let exe = helper_exe().ok_or("Packet capture is not unlocked yet.")?;
    let mut child = Command::new(exe)
        .arg("--capture-helper")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start the capture helper: {e}"))?;
    let mut input = Input(BufReader::with_capacity(1 << 18, child.stdout.take().unwrap()));
    if !input.n::<8>().is_ok_and(|m| &m == MAGIC) {
        let _ = child.kill();
        let _ = child.wait();
        return Err("The capture helper is from another version. Unlock packet capture again.".into());
    }
    let locals = net::addresses().into_keys().collect();
    let gen = engine.lock().begin(Source { kind: Kind::Packets, ..Default::default() }, locals);
    #[cfg(target_os = "linux")]
    {
        let e = engine.clone();
        std::thread::spawn(move || crate::sockets::run(e, gen, false));
    }
    #[cfg(target_os = "macos")]
    {
        let e = engine.clone();
        std::thread::spawn(move || crate::nettop::run(e, gen, false));
    }
    std::thread::spawn(move || {
        let end = read_live(&engine, gen, &mut input);
        let _ = child.kill();
        let _ = child.wait();
        if let Err(e) = end {
            engine.with(gen, |s| s.patch_source(|s| s.error = Some(format!("Packet capture stopped: {e}"))));
        }
    });
    Ok(())
}

fn read_live(engine: &Engine, gen: u64, input: &mut Input<impl Read>) -> io::Result<()> {
    let mut sniff = Sniffer::default();
    let mut links: HashMap<u16, (u16, i32)> = HashMap::new();
    let (mut data, mut troubles) = (vec![], vec![]);
    loop {
        let alive = match input.n::<1>()?[0] {
            BEAT => engine.with(gen, |_| ()),
            IFACE => {
                let (idx, dev) = input.text()?;
                let lt = i32::from_le_bytes(input.n()?);
                engine.with(gen, |s| {
                    links.insert(idx, (s.iface(&Iface::new(&dev)), lt));
                })
            }
            TROUBLE => {
                troubles.push(input.text()?.1);
                // One odd interface is fine; no interface at all is not.
                if links.is_empty() {
                    return Err(io::Error::other(troubles.join("; ")));
                }
                Some(())
            }
            DROPS => {
                let n = u64::from_le_bytes(input.n()?);
                engine.with(gen, |s| {
                    if s.source.dropped != n {
                        s.patch_source(|s| s.dropped = n);
                    }
                })
            }
            PACKET => {
                let idx = u16::from_le_bytes(input.n()?);
                let ts = f64::from_le_bytes(input.n()?);
                let orig_len = u32::from_le_bytes(input.n()?);
                let len = u32::from_le_bytes(input.n()?);
                if len > MAX_FRAME {
                    return Err(io::Error::other("unexpected data from the helper"));
                }
                data.resize(len as usize, 0);
                input.0.read_exact(&mut data)?;
                let Some(&(via, linktype)) = links.get(&idx) else { continue };
                let p = parse::parse(linktype, &data);
                let name = p.as_ref().and_then(|p| sniff.name(p));
                engine.with(gen, |s| {
                    if let Some(p) = &p {
                        s.packet(via, p, RawRef { ts, linktype, orig_len, data: &data }, name);
                    }
                })
            }
            _ => return Err(io::Error::other("unexpected data from the helper")),
        };
        if alive.is_none() {
            return Ok(());
        }
    }
}

/// Finds host names in payloads, joining ClientHellos split across segments.
#[derive(Default)]
struct Sniffer {
    partial: HashMap<(IpAddr, IpAddr, u16, u16), Vec<u8>>,
}

impl Sniffer {
    fn name(&mut self, p: &Parsed) -> Option<String> {
        if p.proto != parse::TCP || p.payload.is_empty() {
            return None;
        }
        let k = (p.src, p.dst, p.sp, p.dp);
        if let Some(buf) = self.partial.get_mut(&k) {
            buf.extend_from_slice(p.payload);
            let (name, full) = (parse::sni(buf), buf.len() > 16_384);
            if name.is_some() || full {
                self.partial.remove(&k);
            }
            return name;
        }
        if parse::is_client_hello(p.payload) {
            let name = parse::sni(p.payload);
            let want = 5 + u16::from_be_bytes([p.payload[3], p.payload[4]]) as usize;
            if name.is_none() && p.payload.len() < want {
                if self.partial.len() > 256 {
                    self.partial.clear();
                }
                self.partial.insert(k, p.payload.to_vec());
            }
            return name;
        }
        parse::http_host(p.payload)
    }
}

fn stamp(h: &pcap::PacketHeader) -> f64 {
    h.ts.tv_sec as f64 * 1000.0 + h.ts.tv_usec as f64 / 1000.0
}

// ---- Capture files -------------------------------------------------------------------

/// Load a capture file. The window gets all of it and controls playback.
pub fn file(engine: Engine, path: &Path) -> Result<(), String> {
    let title = path.file_name().map_or("capture".into(), |n| n.to_string_lossy().into_owned());
    let open = || Capture::from_file(path).map_err(|e| format!("Could not read {title}: {e}"));
    // First pass: work out whose capture this is, and how long it runs.
    let mut cap = open()?;
    let lt = cap.get_datalink().0;
    let mut tally: HashMap<IpAddr, u32> = HashMap::new();
    let (mut from, mut to, mut n) = (f64::MAX, 0f64, 0);
    while let Ok(pkt) = cap.next_packet() {
        if let Some(p) = parse::parse(lt, pkt.data) {
            for ip in [p.src, p.dst] {
                if !ip.is_multicast() {
                    *tally.entry(ip).or_default() += 1;
                }
            }
            from = from.min(stamp(pkt.header));
            to = to.max(stamp(pkt.header));
            n += 1;
        }
        if n >= MAX_FILE_PACKETS {
            break;
        }
    }
    if n == 0 {
        return Err(format!("{title} holds no packets this app can read."));
    }
    let us = tally.iter().max_by_key(|(ip, n)| (private(ip), **n)).map(|(ip, _)| *ip);
    let mut cap = open()?;
    let mut s = engine.lock();
    let gen = s.begin(
        Source { kind: Kind::File, name: title, from, to, loading: true, cut: n >= MAX_FILE_PACKETS, ..Default::default() },
        us.into_iter().collect(),
    );
    let via = s.iface(&Iface { dev: "file".into(), label: "Recorded network".into(), kind: net::IfKind::Other });
    drop(s);
    std::thread::spawn(move || {
        let bucket = (TICK_MS as f64).max((to - from) / 50_000.0);
        let mut sniff = Sniffer::default();
        let mut edge = from + bucket;
        let mut done = 0;
        while let Ok(pkt) = cap.next_packet() {
            let Some(p) = parse::parse(lt, pkt.data) else { continue };
            let ts = stamp(pkt.header);
            let name = sniff.name(&p);
            let ok = engine.with(gen, |s| {
                if ts > edge {
                    s.flush(edge);
                    edge = ts + bucket;
                }
                s.packet(via, &p, RawRef { ts, linktype: lt, orig_len: pkt.header.len, data: pkt.data }, name);
            });
            done += 1;
            if ok.is_none() || done >= MAX_FILE_PACKETS {
                break;
            }
        }
        engine.with(gen, |s| {
            s.flush(edge);
            s.patch_source(|s| s.loading = false);
        });
    });
    Ok(())
}

/// Retained packets as a classic .pcap file, which holds one link type only.
pub fn export(engine: &Engine) -> Vec<u8> {
    let s = engine.lock();
    let mut tally: HashMap<i32, usize> = HashMap::new();
    for r in &s.ring {
        *tally.entry(r.linktype).or_default() += 1;
    }
    let lt = tally.into_iter().max_by_key(|x| x.1).map_or(1, |x| x.0);
    let mut out = vec![];
    for v in [0xa1b2c3d4u32, 0x0004_0002, 0, 0, 65_535, lt as u32] {
        out.extend(v.to_le_bytes());
    }
    for r in s.ring.iter().filter(|r| r.linktype == lt) {
        let us = (r.ts * 1000.0).round() as u64;
        for v in [(us / 1_000_000) as u32, (us % 1_000_000) as u32, r.data.len() as u32, r.orig_len] {
            out.extend(v.to_le_bytes());
        }
        out.extend_from_slice(&r.data);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::tests::{hello, tcp};

    #[test]
    fn export_then_reload() {
        let e = Engine::new();
        e.lock().begin(Source { kind: Kind::File, ..Default::default() }, HashSet::new());
        let d = tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x18, &hello("example.com"));
        let p = parse::parse(1, &d).unwrap();
        for i in 0..3 {
            let ts = 1_700_000_000_000.0 + i as f64 * 400.0;
            e.lock().packet(0, &p, RawRef { ts, linktype: 1, orig_len: d.len() as u32, data: &d }, None);
        }
        let path = std::env::temp_dir().join(format!("wireSHREK-test-{}.pcap", std::process::id()));
        std::fs::write(&path, export(&e)).unwrap();
        file(e.clone(), &path).unwrap();
        for _ in 0..200 {
            if !e.lock().source.loading {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(&path).unwrap();
        let s = e.lock();
        assert_eq!(s.ring.len(), 3);
        assert_eq!(s.ring[1].ts - s.ring[0].ts, 400.0);
        assert!(s.locals.contains(&"10.0.0.2".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn split_client_hello_is_joined() {
        let h = hello("split.example.com");
        let (a, b) = h.split_at(60);
        let mut s = Sniffer::default();
        let (da, db) = (
            tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x18, a),
            tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x18, b),
        );
        // The record length must promise more than the first part holds.
        let mut first = parse::parse(1, &da).unwrap();
        let mut whole = first.payload.to_vec();
        whole[4] = h.len() as u8;
        first.payload = &whole;
        assert_eq!(s.name(&first), None);
        assert_eq!(s.name(&parse::parse(1, &db).unwrap()).as_deref(), Some("split.example.com"));
    }

    #[test]
    fn helper_stream_becomes_flows() {
        let e = Engine::new();
        let gen = e.lock().begin(Source { kind: Kind::Packets, ..Default::default() }, ["10.0.0.2".parse().unwrap()].into());
        let d = tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x18, &hello("example.com"));
        let mut b = text(IFACE, 7, "wg0");
        b.extend(1i32.to_le_bytes());
        b.push(PACKET);
        b.extend(7u16.to_le_bytes());
        b.extend(5f64.to_le_bytes());
        b.extend((d.len() as u32).to_le_bytes());
        b.extend((d.len() as u32).to_le_bytes());
        b.extend(&d);
        // A truncated stream ends in an error, never a panic.
        assert!(read_live(&e, gen, &mut Input(&b[..])).is_err());
        assert_eq!(e.lock().raw(1).unwrap().data[..], d[..]);
        let mut evil = b[..b.len() - d.len() - 4].to_vec();
        evil.extend(u32::MAX.to_le_bytes());
        assert!(read_live(&e, gen, &mut Input(&evil[..])).is_err());
    }
}
