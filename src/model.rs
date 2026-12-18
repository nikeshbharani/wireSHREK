//! The traffic log and everything derived from it. The log is the single source
//! of truth and a playhead reads it, which is what makes rewinding possible.

use crate::engine::{Counts, FlowInfo, Kind, Msg, Place, Pkt, Source, Tick};
use crate::net::{IfKind, Iface};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

const TAU: f64 = 1100.0; // smoothing window for rates, ms
const KEEP: f64 = 10.0 * 60_000.0; // how far back live traffic can be rewound
pub const RHYTHM: f64 = 30_000.0; // span of the Timeline view
const LAG: f64 = 150.0; // stay this far behind live, to absorb jitter

#[derive(Clone, Copy)]
pub struct Meter {
    /// Totals: bytes sent, packets sent, bytes received, packets received.
    pub n: Counts,
    rate: [f64; 2],
    pub last: f64,
}
impl Default for Meter {
    fn default() -> Self {
        Meter { n: [0; 4], rate: [0.0; 2], last: f64::NEG_INFINITY }
    }
}
impl Meter {
    fn feed(&mut self, t: f64, c: &Counts) {
        if t > self.last {
            let k = (-(t - self.last) / TAU).exp();
            self.rate = [self.rate[0] * k, self.rate[1] * k];
            self.last = t;
        }
        self.add(c);
        self.rate[0] += c[0] as f64 * 1000.0 / TAU;
        self.rate[1] += c[2] as f64 * 1000.0 / TAU;
    }
    fn add(&mut self, c: &Counts) {
        (0..4).for_each(|i| self.n[i] += c[i]);
    }
    /// Smoothed bytes per second at time t: [sent, received].
    pub fn rate(&self, t: f64) -> [f64; 2] {
        let k = (-(t - self.last).max(0.0) / TAU).exp();
        [self.rate[0] * k, self.rate[1] * k]
    }
    pub fn bytes(&self) -> u64 {
        self.n[0] + self.n[2]
    }
}

pub struct Flow {
    pub info: FlowInfo,
    pub m: Meter,
    pub link: usize,
}

/// All flows between one app and one site, of one kind, through one interface.
pub struct Link {
    pub app: String,
    pub site: String,
    pub via: u16,
    pub cls: u8,
    pub place: Place,
    pub m: Meter,
    pub flows: BTreeSet<u32>,
    /// Set when its flows turned out to belong under a better name.
    pub moved: Option<usize>,
    /// Index of the ribbon drawn for it, if any.
    pub wire: Option<usize>,
}

#[derive(Clone)]
pub struct Mark {
    pub t: f64,
    pub link: usize,
    pub c: Counts,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Dir {
    #[default]
    Both,
    Received,
    Sent,
}

/// What to show. Empty sets mean "everything".
#[derive(Clone, PartialEq)]
pub struct Filter {
    pub text: String,
    pub apps: BTreeSet<String>,
    pub sites: BTreeSet<String>,
    pub places: BTreeSet<Place>,
    /// Interface labels switched off.
    pub no_via: BTreeSet<String>,
    pub classes: [bool; 6],
    pub dir: Dir,
}
impl Default for Filter {
    fn default() -> Self {
        Filter {
            text: String::new(),
            apps: BTreeSet::new(),
            sites: BTreeSet::new(),
            places: BTreeSet::new(),
            // Programs here talking to each other is rarely what people look for.
            no_via: ["Inside this computer".to_string()].into(),
            classes: [true; 6],
            dir: Dir::Both,
        }
    }
}
impl Filter {
    /// Zero out the direction that is filtered away.
    pub fn mask(&self, c: &Counts) -> Counts {
        match self.dir {
            Dir::Both => *c,
            Dir::Sent => [c[0], c[1], 0, 0],
            Dir::Received => [0, 0, c[2], c[3]],
        }
    }
    pub fn rate(&self, r: [f64; 2]) -> [f64; 2] {
        match self.dir {
            Dir::Both => r,
            Dir::Sent => [r[0], 0.0],
            Dir::Received => [0.0, r[1]],
        }
    }
    fn text_hits(&self, f: &FlowInfo) -> bool {
        let q = self.text.trim().to_lowercase();
        q.is_empty()
            || f.rp.to_string() == q
            || f.lp.to_string() == q
            || [f.app.as_str(), &f.site, &f.host, f.svc, &f.ip.to_string(), crate::words::CLASSES[f.cls as usize].name]
                .iter()
                .any(|s| s.to_lowercase().contains(&q))
    }
}

pub struct Model {
    pub source: Source,
    pub ifaces: Vec<Iface>,
    pub flows: HashMap<u32, Flow>,
    pub links: Vec<Link>,
    by_key: HashMap<(String, String, u16, u8), usize>,
    pub total: Meter,
    pub log: VecDeque<Tick>,
    cursor: usize,
    /// Totals of entries trimmed off the log.
    base: HashMap<u32, Counts>,
    pub marks: VecDeque<Mark>,
    pub bins: BTreeMap<i64, [u64; 2]>,
    pub bin_ms: f64,
    pub playhead: Option<f64>,
    pub live: bool,
    pub playing: bool,
    pub speed: f64,
    known: HashSet<(String, String)>,
    /// Traffic that just played, for the scene to animate.
    pub fresh: Vec<(usize, Counts)>,
    /// App and site pairs seen for the first time.
    pub news: Vec<(String, String)>,
}

impl Model {
    pub fn new() -> Self {
        Model {
            source: Source::default(), ifaces: vec![], flows: HashMap::new(), links: vec![], by_key: HashMap::new(),
            total: Meter::default(), log: VecDeque::new(), cursor: 0, base: HashMap::new(), marks: VecDeque::new(),
            bins: BTreeMap::new(), bin_ms: 500.0, playhead: None, live: true, playing: true, speed: 1.0,
            known: HashSet::new(), fresh: vec![], news: vec![],
        }
    }

    pub fn is_file(&self) -> bool {
        self.source.kind == Kind::File
    }
    pub fn first(&self) -> f64 {
        self.log.front().map_or(0.0, |t| t.t)
    }
    pub fn last(&self) -> f64 {
        self.log.back().map_or(0.0, |t| t.t)
    }
    pub fn now(&self) -> f64 {
        self.playhead.unwrap_or(0.0)
    }
    pub fn via(&self, i: u16) -> &str {
        self.ifaces.get(i as usize).map_or("Network", |i| &i.label)
    }

    pub fn apply(&mut self, m: Msg) {
        match m {
            Msg::Reset(s) => {
                *self = Model::new();
                self.live = s.kind != Kind::File;
                if s.kind == Kind::File {
                    self.bin_ms = ((s.to - s.from) / 1200.0).max(50.0);
                }
                self.source = s;
            }
            Msg::Source(s) => self.source = s,
            Msg::Ifaces(i) => self.ifaces = i,
            Msg::Flows(fs) => fs.into_iter().for_each(|f| self.place(f)),
            Msg::Tick(t) => self.tick(t),
        }
    }

    /// Put a flow in the link it belongs to, moving its totals along.
    fn place(&mut self, info: FlowInfo) {
        let key = (info.app.clone(), info.site.clone(), info.via, info.cls);
        let to = *self.by_key.entry(key).or_insert_with(|| {
            self.links.push(Link {
                app: info.app.clone(), site: info.site.clone(), via: info.via, cls: info.cls, place: info.place,
                m: Meter::default(), flows: BTreeSet::new(), moved: None, wire: None,
            });
            self.links.len() - 1
        });
        self.links[to].moved = None;
        self.links[to].flows.insert(info.id);
        let id = info.id;
        let Some(f) = self.flows.get_mut(&id) else {
            self.flows.insert(id, Flow { info, m: Meter::default(), link: to });
            return;
        };
        f.info = info;
        let from = std::mem::replace(&mut f.link, to);
        if from == to {
            return;
        }
        let (n, last) = (f.m.n, f.m.last);
        self.links[to].m.add(&n);
        self.links[to].m.last = self.links[to].m.last.max(last);
        let old = &mut self.links[from];
        (0..4).for_each(|i| old.m.n[i] = old.m.n[i].saturating_sub(n[i]));
        old.flows.remove(&id);
        if old.flows.is_empty() {
            // Same conversation, better name: keep its look and motion going.
            old.moved = Some(to);
            let rate = old.m.rate;
            if self.links[to].m.rate == [0.0; 2] {
                self.links[to].m.rate = rate;
            }
        }
    }

    /// Where a link's traffic is shown now.
    pub fn current(&self, mut l: usize) -> usize {
        for _ in 0..8 {
            match self.links[l].moved {
                Some(n) => l = n,
                None => break,
            }
        }
        l
    }

    fn tick(&mut self, t: Tick) {
        if !t.f.is_empty() {
            let b = self.bins.entry((t.t / self.bin_ms).floor() as i64).or_default();
            for (_, c) in &t.f {
                b[0] += c[0];
                b[1] += c[2];
            }
        }
        self.log.push_back(t);
        if !self.is_file() && self.last() - self.first() > KEEP + 15_000.0 {
            self.trim();
        }
    }

    fn trim(&mut self) {
        let edge = self.last() - KEEP;
        if self.playhead.is_some_and(|p| p < edge) {
            self.seek(edge);
        }
        while self.log.front().is_some_and(|t| t.t < edge) {
            for (id, c) in self.log.pop_front().unwrap().f {
                let b = self.base.entry(id).or_default();
                (0..4).for_each(|i| b[i] += c[i]);
            }
            self.cursor = self.cursor.saturating_sub(1);
        }
        let first = (edge / self.bin_ms) as i64;
        self.bins = self.bins.split_off(&first);
        // Forget flows that nothing in the log mentions any more.
        if self.flows.len() > 4000 {
            let (links, base) = (&mut self.links, &mut self.base);
            self.flows.retain(|id, f| {
                let keep = f.m.last > edge || f.m.last == f64::NEG_INFINITY;
                if !keep {
                    links[f.link].flows.remove(id);
                    base.remove(id);
                }
                keep
            });
        }
    }

    fn play(&mut self, i: usize, quiet: bool) {
        let t = self.log[i].t;
        for k in 0..self.log[i].f.len() {
            let (id, c) = self.log[i].f[k];
            let Some(f) = self.flows.get_mut(&id) else { continue };
            f.m.feed(t, &c);
            let l = &mut self.links[f.link];
            l.m.feed(t, &c);
            self.total.feed(t, &c);
            self.marks.push_back(Mark { t, link: f.link, c });
            if !quiet {
                self.fresh.push((f.link, c));
                let pair = (l.app.clone(), l.site.clone());
                if self.known.insert(pair.clone()) {
                    self.news.push(pair);
                }
            }
        }
    }

    /// Jump to time t by replaying the log silently up to it.
    pub fn seek(&mut self, t: f64) {
        let t = t.clamp(self.first(), self.last().max(self.first()));
        self.total = Meter::default();
        self.flows.values_mut().for_each(|f| f.m = Meter::default());
        self.links.iter_mut().for_each(|l| l.m = Meter::default());
        for (id, c) in &self.base {
            self.total.add(c);
            if let Some(f) = self.flows.get_mut(id) {
                f.m.add(c);
                self.links[f.link].m.add(c);
            }
        }
        self.marks.clear();
        self.fresh.clear();
        self.cursor = 0;
        while self.cursor < self.log.len() && self.log[self.cursor].t <= t {
            self.play(self.cursor, true);
            self.cursor += 1;
        }
        self.playhead = Some(t);
        self.prune();
    }

    fn prune(&mut self) {
        let edge = self.now() - RHYTHM - 1000.0;
        while self.marks.front().is_some_and(|m| m.t < edge) {
            self.marks.pop_front();
        }
    }

    pub fn go_live(&mut self) {
        if !self.is_file() {
            (self.live, self.playing, self.speed) = (true, true, 1.0);
            self.seek(self.last() - LAG);
        }
    }

    /// Advance the playhead by dt real seconds. Returns the animation rate.
    pub fn step(&mut self, dt: f64) -> f32 {
        if self.log.is_empty() {
            return 1.0;
        }
        if self.playhead.is_none() {
            if self.is_file() {
                self.playhead = Some(self.first() - 300.0);
            } else {
                self.seek(self.last() - LAG);
            }
        }
        let (last, mut p) = (self.last(), self.now());
        if self.live {
            let target = last - LAG;
            if (target - p).abs() > 2500.0 {
                self.seek(target);
                return 1.0;
            }
            p += dt * 1000.0;
            p += (target - p) * (dt * 2.0).min(1.0);
            p = p.min(last);
        } else if self.playing {
            p += dt * 1000.0 * self.speed;
            // Skip dead air in recordings rather than making people wait.
            if let Some(n) = self.log.get(self.cursor).filter(|n| self.is_file() && n.t - p > 3000.0) {
                p = n.t - 300.0;
            }
            if self.is_file() && p >= last {
                p = last;
                self.playing = self.source.loading;
            } else if !self.is_file() && p >= last - LAG {
                (self.live, self.speed) = (true, 1.0);
            }
        }
        self.playhead = Some(p);
        while self.cursor < self.log.len() && self.log[self.cursor].t <= p {
            self.play(self.cursor, false);
            self.cursor += 1;
        }
        self.prune();
        if self.playing || self.live { self.speed.clamp(0.1, 2.5) as f32 } else { 0.0 }
    }

    /// Does the filter let this link through?
    pub fn shows(&self, f: &Filter, l: &Link) -> bool {
        self.shows_but(f, l, "")
    }

    /// The same, ignoring one part of the filter. Menus use this to list the
    /// choices that would still lead somewhere.
    pub fn shows_but(&self, f: &Filter, l: &Link, skip: &str) -> bool {
        l.moved.is_none()
            && f.classes[l.cls as usize]
            && (skip == "via" || !f.no_via.contains(self.via(l.via)))
            && (skip == "apps" || f.apps.is_empty() || f.apps.contains(&l.app))
            && (skip == "sites" || f.sites.is_empty() || f.sites.contains(&l.site))
            && (f.places.is_empty() || f.places.contains(&l.place))
            && (f.text.trim().is_empty() || l.flows.iter().filter_map(|i| self.flows.get(i)).any(|x| f.text_hits(&x.info)))
    }

    /// Bytes per half second over the last minute for some links: [sent, received].
    pub fn history(&self, links: &HashSet<usize>) -> Vec<[f32; 2]> {
        const N: usize = 120;
        let mut out = vec![[0f32; 2]; N];
        let now = self.now();
        for e in self.log.iter().take(self.cursor).rev() {
            let b = ((now - e.t) / 500.0).max(0.0) as usize;
            if b >= N {
                break;
            }
            for (id, c) in &e.f {
                if self.flows.get(id).is_some_and(|f| links.contains(&f.link)) {
                    out[N - 1 - b][0] += c[0] as f32;
                    out[N - 1 - b][1] += c[2] as f32;
                }
            }
        }
        out
    }

    /// The newest packets at the playhead that pass `test`.
    pub fn packets(&self, max: usize, test: impl Fn(&Flow, &Pkt) -> bool) -> Vec<Pkt> {
        self.log
            .iter()
            .take(self.cursor)
            .rev()
            .flat_map(|e| e.p.iter().rev())
            .filter(|p| self.flows.get(&p.flow).is_some_and(|f| test(f, p)))
            .take(max)
            .cloned()
            .collect()
    }

    pub fn has_loopback_only(&self) -> bool {
        !self.ifaces.is_empty() && self.ifaces.iter().all(|i| i.kind == IfKind::Loopback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: u32, site: &str) -> FlowInfo {
        FlowInfo {
            id, app: "a".into(), svc: "TLS", cls: 0, host: site.into(), site: site.into(), place: Place::Internet,
            via: 0, ip: "1.1.1.1".parse().unwrap(), rp: 443, l: "10.0.0.1".parse().unwrap(), lp: 5, rtt: 1.0,
        }
    }

    #[test]
    fn totals_survive_renames_seeks_and_trimming() {
        let mut m = Model::new();
        m.apply(Msg::Reset(Source { kind: Kind::Demo, ..Default::default() }));
        m.apply(Msg::Flows(vec![info(1, "1.1.1.1"), info(2, "b.test")]));
        let mut sum = 0;
        for i in 0..15_000u64 {
            m.apply(Msg::Tick(Tick { t: 1e6 + i as f64 * 50.0, f: vec![(1 + (i % 2) as u32, [i, 1, 2 * i, 1])], p: vec![] }));
            m.step(0.05);
            sum += 3 * i;
            if i == 7000 {
                m.apply(Msg::Flows(vec![info(1, "a.test")]));
            }
        }
        assert!(m.last() - m.first() <= KEEP + 15_000.0, "log is trimmed");
        let links = |m: &Model| m.links.iter().map(|l| l.m.bytes()).sum::<u64>();
        m.seek(m.last());
        assert_eq!((m.total.bytes(), links(&m)), (sum, sum));
        assert_eq!(m.links.iter().filter(|l| l.moved.is_none()).count(), 2);
        assert_eq!(m.links[m.current(0)].site, "a.test");
        m.live = false;
        m.seek(m.first() + 1000.0);
        assert!(m.total.bytes() < sum);
        assert_eq!(m.total.bytes(), links(&m));
    }

    #[test]
    fn filters() {
        let mut m = Model::new();
        m.apply(Msg::Ifaces(vec![Iface::new("wlan0")]));
        m.apply(Msg::Flows(vec![info(1, "a.test"), info(2, "b.test")]));
        let count = |f: &Filter| m.links.iter().filter(|l| m.shows(f, l)).count();
        let f = Filter::default();
        assert_eq!(count(&f), 2);
        assert_eq!(count(&Filter { sites: ["a.test".into()].into(), ..f.clone() }), 1);
        assert_eq!(count(&Filter { no_via: ["Wi-Fi".into()].into(), ..f.clone() }), 0);
        assert_eq!(count(&Filter { text: "B.TEST".into(), ..f.clone() }), 1);
        assert_eq!(count(&Filter { text: "443".into(), ..f.clone() }), 2);
        assert_eq!(count(&Filter { places: [Place::Nearby].into(), ..f }), 0);
    }
}
