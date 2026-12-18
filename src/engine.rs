//! Shared state: turns packets or counters from any source into flows, and
//! hands compact ticks to the window.

use crate::net::Iface;
use crate::parse::{self, Parsed};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const TICK_MS: u64 = 50;
const RING_LIVE: usize = 64 << 20;
const RING_FILE: usize = 512 << 20;
const PACKETS_PER_TICK: usize = 200;
const MAX_FLOWS: usize = 20_000;
/// Ticks kept for a window that is hidden and not reading: ten minutes.
const MAX_WAITING: usize = 10 * 60_000 / TICK_MS as usize;

/// One conversation, always seen from "our" side: `l` is local, `r` is remote.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    /// Index into `State::ifaces`.
    pub via: u16,
    pub proto: u8,
    pub l: IpAddr,
    pub lp: u16,
    pub r: IpAddr,
    pub rp: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub pid: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    None,
    Connections,
    Packets,
    File,
    Demo,
}

#[derive(Clone, Debug, Default)]
pub struct Source {
    pub kind: Kind,
    pub name: String,
    /// Time span of a capture file, ms.
    pub from: f64,
    pub to: f64,
    pub loading: bool,
    /// Not everything in the file was loaded.
    pub cut: bool,
    pub error: Option<String>,
    /// Packets the system had to skip because they came too fast.
    pub dropped: u64,
}

/// Where the far end of a conversation is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub enum Place {
    Internet,
    Nearby,
    Everyone,
    ThisComputer,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct FlowInfo {
    pub id: u32,
    pub app: String,
    pub svc: &'static str,
    pub cls: u8,
    pub host: String,
    pub site: String,
    pub place: Place,
    pub via: u16,
    pub ip: IpAddr,
    pub rp: u16,
    pub l: IpAddr,
    pub lp: u16,
    /// Round trip in ms; zero when unknown.
    pub rtt: f32,
}

/// Bytes sent, packets sent, bytes received, packets received.
pub type Counts = [u64; 4];

#[derive(Clone, Debug)]
pub struct Pkt {
    pub id: u64,
    pub flow: u32,
    pub up: bool,
    pub len: u32,
    pub ts: f64,
    pub info: String,
}

#[derive(Clone, Debug, Default)]
pub struct Tick {
    pub t: f64,
    pub f: Vec<(u32, Counts)>,
    pub p: Vec<Pkt>,
}

pub enum Msg {
    Reset(Source),
    Source(Source),
    Ifaces(Vec<Iface>),
    Flows(Vec<FlowInfo>),
    Tick(Tick),
}

struct Flow {
    id: u32,
    app: Option<App>,
    svc: &'static str,
    cls: u8,
    /// Name carried by the connection itself (TLS SNI or HTTP Host).
    own_name: Option<String>,
    rtt: f32,
    last: Instant,
    dirty: bool,
}

pub struct Raw {
    id: u64,
    pub ts: f64,
    pub linktype: i32,
    pub orig_len: u32,
    pub data: Box<[u8]>,
}

pub struct State {
    /// Bumped on every source change, so stragglers from the old one are ignored.
    pub gen: u64,
    pub source: Source,
    pub locals: HashSet<IpAddr>,
    router: Option<IpAddr>,
    ifaces: Vec<Iface>,
    flows: HashMap<Key, Flow>,
    next_flow: u32,
    next_packet: u64,
    ports: HashMap<(u8, u16), App>,
    names: HashMap<IpAddr, String>,
    ptr_asked: HashSet<IpAddr>,
    ptr: Option<Sender<IpAddr>>,
    pub ring: VecDeque<Raw>,
    ring_bytes: usize,
    inbox: VecDeque<Msg>,
    waiting: usize,
    acc: HashMap<u32, Counts>,
    packets: Vec<Pkt>,
}

#[derive(Clone)]
pub struct Engine(Arc<Mutex<State>>);

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

pub fn private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_private() || v.is_link_local() || (o[0] == 100 && o[1] & 0xc0 == 64)
        }
        IpAddr::V6(v) => matches!(v.segments()[0] & 0xffc0, 0xfe80 | 0xfec0) || v.segments()[0] & 0xfe00 == 0xfc00,
    }
}

fn group(ip: &IpAddr) -> bool {
    ip.is_multicast() || matches!(ip, IpAddr::V4(v) if v.is_broadcast() || v.octets()[3] == 255)
}

/// Who runs an address block, for the big networks whose ranges are stable.
/// A fallback for addresses that have no name of their own.
fn operator(ip: &IpAddr) -> Option<&'static str> {
    let hit = |net: &str, bits: u32| match (ip, net.parse().unwrap()) {
        (IpAddr::V4(a), IpAddr::V4(b)) => (u32::from(*a) ^ u32::from(b)) >> (32 - bits) == 0,
        (IpAddr::V6(a), IpAddr::V6(b)) => (u128::from(*a) ^ u128::from(b)) >> (128 - bits) == 0,
        _ => false,
    };
    [
        ("Google", "142.250.0.0", 15), ("Google", "172.217.0.0", 16), ("Google", "216.58.192.0", 19),
        ("Google", "8.8.8.0", 24), ("Google", "8.8.4.0", 24),
        ("Google", "2001:4860::", 32), ("Google", "2607:f8b0::", 32), ("Google", "2404:6800::", 32),
        ("Google", "2a00:1450::", 32), ("Google Cloud", "2600:1900::", 28), ("Google Cloud", "34.64.0.0", 10), ("Google Cloud", "34.128.0.0", 10),
        ("Cloudflare", "104.16.0.0", 13), ("Cloudflare", "104.24.0.0", 14), ("Cloudflare", "172.64.0.0", 13), ("Cloudflare", "1.1.1.0", 24),
        ("Cloudflare", "162.158.0.0", 15), ("Cloudflare", "2606:4700::", 32),
        ("Fastly", "151.101.0.0", 16), ("Fastly", "199.232.0.0", 16), ("Fastly", "2a04:4e42::", 32),
        ("GitHub", "140.82.112.0", 20), ("GitHub", "185.199.108.0", 22),
        ("Microsoft", "20.33.0.0", 16), ("Microsoft", "20.192.0.0", 10), ("Microsoft", "13.107.0.0", 16),
        ("Microsoft", "2620:1ec::", 36), ("Microsoft", "2603:1000::", 24), ("Apple", "17.0.0.0", 8), ("Apple", "2620:149::", 32),
        ("Meta", "157.240.0.0", 16), ("Meta", "2a03:2880::", 32),
        ("Amazon AWS", "2600:1f00::", 24), ("Amazon CloudFront", "2600:9000::", 28),
        ("Akamai", "2a02:26f0::", 32), ("Anthropic", "160.79.104.0", 21),
    ]
    .iter()
    .find(|(_, net, bits)| hit(net, *bits))
    .map(|x| x.0)
}

/// Collapse a hostname to the site people would recognise.
pub fn site(host: &str) -> String {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    for (suffix, name) in [
        ("1e100.net", "Google"),
        ("googleusercontent.com", "Google Cloud"),
        ("amazonaws.com", "Amazon AWS"),
        ("cloudfront.net", "Amazon CloudFront"),
        ("akamaitechnologies.com", "Akamai"),
        ("akamaiedge.net", "Akamai"),
        ("fbcdn.net", "Facebook"),
        ("msedge.net", "Microsoft"),
        ("azure.com", "Microsoft Azure"),
    ] {
        if h == suffix || h.ends_with(&format!(".{suffix}")) {
            return name.into();
        }
    }
    let parts: Vec<&str> = h.split('.').collect();
    let n = parts.len();
    // "co.uk"-style suffixes need one more label to be meaningful.
    let second = n > 2
        && parts[n - 1].len() == 2
        && matches!(parts[n - 2], "co" | "com" | "net" | "org" | "ac" | "gov" | "edu" | "ne" | "or");
    let keep = if second { 3 } else { 2 };
    parts[n.saturating_sub(keep)..].join(".")
}

impl Engine {
    pub fn new() -> Self {
        let e = Engine(Arc::new(Mutex::new(State {
            gen: 0,
            source: Source::default(),
            locals: HashSet::new(),
            router: None,
            ifaces: vec![],
            flows: HashMap::new(),
            next_flow: 0,
            next_packet: 0,
            ports: HashMap::new(),
            names: HashMap::new(),
            ptr_asked: HashSet::new(),
            ptr: None,
            ring: VecDeque::new(),
            ring_bytes: 0,
            inbox: VecDeque::new(),
            waiting: 0,
            acc: HashMap::new(),
            packets: vec![],
        })));
        let t = Arc::downgrade(&e.0);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(TICK_MS));
            let Some(s) = t.upgrade() else { return };
            let mut s = s.lock().unwrap_or_else(|p| p.into_inner());
            if !matches!(s.source.kind, Kind::File | Kind::None) {
                s.flush(now_ms());
            }
        });
        e
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Run `f` only while source generation `gen` is current.
    pub fn with<T>(&self, gen: u64, f: impl FnOnce(&mut State) -> T) -> Option<T> {
        let mut s = self.lock();
        (s.gen == gen).then(|| f(&mut s))
    }

    /// Everything that happened since the last call.
    pub fn take(&self) -> VecDeque<Msg> {
        let mut s = self.lock();
        s.waiting = 0;
        std::mem::take(&mut s.inbox)
    }

    /// Name addresses by reverse DNS. A few workers, since lookups can stall.
    pub fn enable_reverse_dns(&self) {
        let (tx, rx) = std::sync::mpsc::channel::<IpAddr>();
        let rx = Arc::new(Mutex::new(rx));
        self.lock().ptr = Some(tx);
        for _ in 0..4 {
            let (rx, e): (Arc<Mutex<Receiver<IpAddr>>>, _) = (rx.clone(), self.clone());
            std::thread::spawn(move || loop {
                let Ok(ip) = rx.lock().unwrap().recv() else { return };
                if let Ok(h) = dns_lookup::lookup_addr(&ip) {
                    if h != ip.to_string() && h != "_gateway" {
                        e.lock().learn_name(ip, h, false);
                    }
                }
            });
        }
    }
}

impl State {
    /// Switch source: forget everything and tell the window to start over.
    pub fn begin(&mut self, source: Source, locals: HashSet<IpAddr>) -> u64 {
        self.gen += 1;
        self.source = source;
        self.locals = locals;
        let here = matches!(self.source.kind, Kind::Connections | Kind::Packets);
        self.router = here.then(crate::net::gateway).flatten();
        self.ifaces.clear();
        self.flows.clear();
        self.ports.clear();
        self.names.clear();
        self.ptr_asked.clear();
        self.ring.clear();
        self.ring_bytes = 0;
        self.acc.clear();
        self.packets.clear();
        self.inbox.clear();
        self.waiting = 0;
        self.inbox.push_back(Msg::Reset(self.source.clone()));
        self.gen
    }

    /// Update details of the current source (an error, "finished loading").
    pub fn patch_source(&mut self, f: impl FnOnce(&mut Source)) {
        f(&mut self.source);
        self.inbox.push_back(Msg::Source(self.source.clone()));
    }

    /// The index for an interface, registering it on first sight.
    pub fn iface(&mut self, i: &Iface) -> u16 {
        if let Some(n) = self.ifaces.iter().position(|x| x.dev == i.dev) {
            return n as u16;
        }
        let mut i = i.clone();
        // Two of a kind need telling apart.
        if self.ifaces.iter().any(|x| x.label == i.label) {
            i.label = format!("{} ({})", i.label, i.dev);
        }
        self.ifaces.push(i);
        self.inbox.push_back(Msg::Ifaces(self.ifaces.clone()));
        (self.ifaces.len() - 1) as u16
    }

    pub fn learn_name(&mut self, ip: IpAddr, name: String, sure: bool) {
        if name.is_empty() || (!sure && self.names.contains_key(&ip)) || self.names.get(&ip) == Some(&name) {
            return;
        }
        self.names.insert(ip, name);
        for (k, f) in &mut self.flows {
            f.dirty |= k.r == ip;
        }
    }

    pub fn set_ports(&mut self, ports: HashMap<(u8, u16), App>) {
        for (k, f) in &mut self.flows {
            if f.app.is_none() {
                f.app = ports.get(&(k.proto, k.lp)).cloned();
                f.dirty |= f.app.is_some();
            }
        }
        self.ports = ports;
    }

    pub fn set_rtt(&mut self, key: &Key, ms: f32) {
        if let Some(f) = self.flows.get_mut(key) {
            if (f.rtt - ms).abs() > f.rtt * 0.25 {
                f.rtt = ms;
                f.dirty = true;
            }
        }
    }

    pub fn set_app(&mut self, key: &Key, app: App) {
        if let Some(f) = self.flows.get_mut(key) {
            if f.app.as_ref() != Some(&app) {
                f.app = Some(app);
                f.dirty = true;
            }
        }
    }

    fn describe(&self, k: &Key, f: &Flow) -> FlowInfo {
        let name = f.own_name.as_ref().or_else(|| self.names.get(&k.r));
        let place = if k.proto == 0 {
            Place::Unknown
        } else if self.locals.contains(&k.r) || k.r.is_loopback() {
            Place::ThisComputer
        } else if group(&k.r) {
            Place::Everyone
        } else if private(&k.r) {
            Place::Nearby
        } else {
            Place::Internet
        };
        let host = match place {
            Place::Unknown => "Calls, games, containers".into(),
            _ => name.cloned().unwrap_or_else(|| k.r.to_string()),
        };
        let far = if self.ports.is_empty() { None } else { self.ports.get(&(k.proto, k.rp)) };
        let site = match (place, name) {
            (Place::Everyone, _) => "Everyone nearby".into(),
            (Place::Unknown, _) => "Not itemised".into(),
            // Talking to another program here: name the program if we can.
            (Place::ThisComputer, _) => far.map_or_else(|| "This computer".into(), |a| a.name.clone()),
            (Place::Nearby, _) if self.router == Some(k.r) => "Your router".into(),
            (Place::Internet, Some(n)) => site(n),
            (Place::Internet, None) => operator(&k.r).map_or_else(|| host.clone(), String::from),
            _ => host.clone(),
        };
        let file = self.source.kind == Kind::File;
        let app = match &f.app {
            Some(a) => a.name.clone(),
            // Captures do not record which app sent what, so name the device.
            None if (file || !self.locals.contains(&k.l)) && !k.l.is_unspecified() => format!("Device {}", k.l),
            None if f.cls == parse::HOUSE || f.cls == parse::LOOKUP => "System".into(),
            None => "Unknown app".into(),
        };
        FlowInfo {
            id: f.id, app, svc: f.svc, cls: f.cls,
            host, site, place, via: k.via, ip: k.r, rp: k.rp, l: k.l, lp: k.lp, rtt: f.rtt,
        }
    }

    fn flow(&mut self, key: Key, svc: (&'static str, u8)) -> &mut Flow {
        if !self.flows.contains_key(&key) {
            if self.flows.len() >= MAX_FLOWS {
                let mut ages: Vec<Instant> = self.flows.values().map(|f| f.last).collect();
                let (_, cut, _) = ages.select_nth_unstable(MAX_FLOWS / 4);
                let cut = *cut;
                self.flows.retain(|_, f| f.last > cut);
            }
            self.next_flow += 1;
            let app = self.ports.get(&(key.proto, key.lp)).cloned();
            self.flows.insert(key, Flow {
                id: self.next_flow, app, svc: svc.0, cls: svc.1, own_name: None,
                rtt: 0.0, last: Instant::now(), dirty: true,
            });
            let quiet = matches!(self.source.kind, Kind::File | Kind::Demo);
            if !quiet && !group(&key.r) && !key.r.is_loopback() && !key.r.is_unspecified()
                && !self.names.contains_key(&key.r) && self.ptr_asked.insert(key.r)
            {
                if let Some(tx) = &self.ptr {
                    let _ = tx.send(key.r);
                }
            }
        }
        let f = self.flows.get_mut(&key).unwrap();
        f.last = Instant::now();
        f
    }

    /// Count traffic on a flow. Returns the flow id.
    pub fn count(&mut self, key: Key, svc: (&'static str, u8), up: bool, bytes: u64, packets: u64) -> u32 {
        let id = self.flow(key, svc).id;
        let a = self.acc.entry(id).or_default();
        let o = if up { 0 } else { 2 };
        a[o] += bytes;
        a[o + 1] += packets;
        id
    }

    /// Decide which end of a packet is "us".
    fn orient(&self, via: u16, p: &Parsed) -> (Key, bool) {
        let (ls, ld) = (self.locals.contains(&p.src), self.locals.contains(&p.dst));
        let up = if ls != ld {
            ls
        } else if group(&p.dst) {
            true
        } else if private(&p.src) != private(&p.dst) {
            private(&p.src)
        } else {
            // Both ends look alike: the one with the higher port is the client.
            p.sp >= p.dp
        };
        let k = if up {
            Key { via, proto: p.proto, l: p.src, lp: p.sp, r: p.dst, rp: p.dp }
        } else {
            Key { via, proto: p.proto, l: p.dst, lp: p.dp, r: p.src, rp: p.sp }
        };
        (k, up)
    }

    /// Account one captured packet. `name` is a hostname found in its payload.
    pub fn packet(&mut self, via: u16, p: &Parsed, raw: RawRef, name: Option<String>) {
        let (key, up) = self.orient(via, p);
        let svc = parse::service(p.proto, p.sp, p.dp, p.payload);
        let id = self.count(key, svc, up, raw.orig_len as u64, 1);
        if let Some(f) = self.flows.get_mut(&key) {
            // Payload evidence can refine a first guess made from ports alone.
            if f.svc != svc.0 && !p.payload.is_empty() && matches!(f.svc, "TCP" | "UDP") {
                (f.svc, f.cls) = svc;
                f.dirty = true;
            }
            if name.is_some() && f.own_name != name {
                f.own_name = name;
                f.dirty = true;
            }
        }
        if svc.0 == "DNS" && p.proto == parse::UDP {
            if let Some(d) = parse::dns(p.payload).filter(|d| d.response) {
                for a in d.addrs {
                    self.learn_name(a, d.question.to_ascii_lowercase(), true);
                }
            }
        }
        self.next_packet += 1;
        if self.packets.len() < PACKETS_PER_TICK {
            self.packets.push(Pkt {
                id: self.next_packet, flow: id, up, len: raw.orig_len, ts: raw.ts, info: parse::info(p, svc.0),
            });
        }
        self.ring_bytes += raw.data.len();
        self.ring.push_back(Raw {
            id: self.next_packet, ts: raw.ts, linktype: raw.linktype, orig_len: raw.orig_len, data: raw.data.into(),
        });
        let cap = if self.source.kind == Kind::File { RING_FILE } else { RING_LIVE };
        while self.ring_bytes > cap {
            if let Some(r) = self.ring.pop_front() {
                self.ring_bytes -= r.data.len();
            }
        }
    }

    pub fn raw(&self, id: u64) -> Option<&Raw> {
        let first = self.ring.front()?.id;
        self.ring.get(id.checked_sub(first)? as usize)
    }

    /// Hand over everything accumulated since the last tick, stamped `t`.
    pub fn flush(&mut self, t: f64) {
        let dirty: Vec<FlowInfo> =
            self.flows.iter().filter(|(_, f)| f.dirty).map(|(k, f)| self.describe(k, f)).collect();
        if !dirty.is_empty() {
            self.flows.values_mut().for_each(|f| f.dirty = false);
            self.inbox.push_back(Msg::Flows(dirty));
        }
        let tick = Tick { t, f: self.acc.drain().collect(), p: std::mem::take(&mut self.packets) };
        self.inbox.push_back(Msg::Tick(tick));
        self.waiting += 1;
        if self.waiting > MAX_WAITING && self.source.kind != Kind::File {
            // Nobody is looking. Drop the oldest traffic, never the labels.
            if let Some(i) = self.inbox.iter().position(|m| matches!(m, Msg::Tick(_))) {
                self.inbox.remove(i);
                self.waiting -= 1;
            }
        }
    }
}

/// A captured frame, borrowed from whoever captured it.
pub struct RawRef<'a> {
    pub ts: f64,
    pub linktype: i32,
    pub orig_len: u32,
    pub data: &'a [u8],
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::tests::{hello, tcp};

    #[test]
    fn sites() {
        for (h, s) in [
            ("api.github.com", "github.com"),
            ("www.bbc.co.uk", "bbc.co.uk"),
            ("lhr25s34-in-f14.1e100.net.", "Google"),
            ("localhost", "localhost"),
            ("bbc.co.uk", "bbc.co.uk"),
        ] {
            assert_eq!(site(h), s);
        }
        assert_eq!(operator(&"2001:4860:4860::8888".parse().unwrap()), Some("Google"));
        assert_eq!(operator(&"104.23.255.255".parse().unwrap()), Some("Cloudflare"));
        assert_eq!(operator(&"104.28.0.0".parse().unwrap()), None);
    }

    #[test]
    fn both_directions_share_one_named_flow() {
        let e = Engine::new();
        let mut s = e.lock();
        s.begin(Source { kind: Kind::File, ..Default::default() }, ["10.0.0.2".parse().unwrap()].into());
        let via = s.iface(&Iface::new("wlan0"));
        let a = tcp([10, 0, 0, 2], [1, 1, 1, 1], 5000, 443, 0x18, &hello("api.example.com"));
        let b = tcp([1, 1, 1, 1], [10, 0, 0, 2], 443, 5000, 0x10, &[]);
        for d in [&a, &b] {
            let p = parse::parse(1, d).unwrap();
            let n = parse::sni(p.payload);
            s.packet(via, &p, RawRef { ts: 1.0, linktype: 1, orig_len: d.len() as u32, data: d }, n);
        }
        s.flush(50.0);
        let inbox = std::mem::take(&mut s.inbox);
        let flows: Vec<_> = inbox.iter().filter_map(|m| if let Msg::Flows(f) = m { Some(f) } else { None }).flatten().collect();
        assert_eq!(flows.len(), 1);
        assert_eq!((flows[0].site.as_str(), flows[0].place), ("example.com", Place::Internet));
        let Some(Msg::Tick(t)) = inbox.back() else { panic!() };
        assert_eq!(t.f, vec![(1, [a.len() as u64, 1, b.len() as u64, 1])]);
        assert_eq!(t.p.len(), 2);
        assert_eq!(s.raw(2).unwrap().data.len(), b.len());
        assert!(s.raw(0).is_none() && s.raw(3).is_none());
    }

    #[test]
    fn a_hidden_window_does_not_grow_memory() {
        let e = Engine::new();
        let mut s = e.lock();
        s.begin(Source { kind: Kind::Demo, ..Default::default() }, HashSet::new());
        for i in 0..MAX_WAITING + 500 {
            s.flush(i as f64);
        }
        assert!(s.inbox.len() <= MAX_WAITING + 1);
        assert!(matches!(s.inbox[0], Msg::Reset(_)));
    }
}
