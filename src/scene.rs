//! Where everything goes and how it moves. Three layouts share one set of
//! nodes, ribbons and packets, so switching between them is a morph.

use crate::engine::Counts;
use crate::gl::{Hub, Picture, RIBBON, SPRITE};
use crate::model::{Filter, Model, RHYTHM};
use crate::words::{speed, CLASSES, NOT_LOCKED};
use eframe::egui::{vec2, Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Stroke};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_PARTICLES: usize = 5000;
const MAX_SPRITES: usize = 20_000;
const MAX_WIRES: usize = 160;
const QUIET_AFTER: f64 = 40_000.0; // a node leaves the stage after this much silence
const MINT: [f32; 3] = [0.35, 0.95, 0.74];
/// Every packet trails the same length: varying it makes speeds hard to compare
/// (Romat et al., INTERACT 2019).
const TRAIL: f32 = 20.0;

pub const INK: Color32 = Color32::from_rgb(0xe9, 0xf5, 0xf0);
pub const SOFT: Color32 = Color32::from_rgb(0xa3, 0xba, 0xb1);
pub const FAINT: Color32 = Color32::from_rgb(0x7d, 0x95, 0x8c);

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Col {
    App,
    Gate,
    Site,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Pick {
    Node(Col, String),
    Wire(String, String, String, u8),
}

pub struct Node {
    pub col: Col,
    pub name: String,
    /// Stands for this many that did not fit.
    pub more: usize,
    pub links: Vec<usize>,
    pub live: bool,
    i: usize,
    cy: Option<f32>,
    ly: Option<f32>,
    ang: Option<f32>,
    r: Option<f32>,
    p3: [f32; 3],
    k: f32,
    pub x: f32,
    pub y: f32,
    tall: f32,
    slot: f32,
    half: f32,
    size: f32,
    alpha: f32,
    energy: f32,
    lit: bool,
    ripple: Option<f32>,
    pub rtt: f32,
    cls: u8,
    unlocked: &'static str,
    pub up: f32,
    pub down: f32,
    bx: Rect,
}

pub struct Wire {
    pub a: usize,
    pub g: usize,
    pub h: usize,
    pub cls: u8,
    pub links: Vec<usize>,
    live: bool,
    pub bps: [f32; 2],
    w: [f32; 2],
    width: f32,
    hub_w: f32,
    ph: [f32; 2],
    alpha: f32,
    seed: f32,
    y: [f32; 3],
    s: [[f32; 8]; 2],
}

struct Particle {
    link: usize,
    up: bool,
    s: f32,
    v: f32,
    lane: f32,
    size: f32,
}

pub struct Scene {
    pub view: usize,
    raw: [f32; 3],
    mix: [f32; 3],
    pub focus: Option<Pick>,
    pub hover: Option<Pick>,
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub dragging: bool,
    /// How much of the picture the tour has revealed: apps, gates, sites, packets.
    pub reveal: [f32; 4],
    shown: [f32; 4],
    pub time: f32,
    w: f32,
    h: f32,
    since_cast: f32,
    pub nodes: Vec<Node>,
    pub wires: Vec<Wire>,
    order: [Vec<usize>; 3],
    cast_of: Vec<(Col, String)>,
    particles: Vec<Particle>,
    center: [f32; 2],
    radius: f32,
    lane_h: f32,
    lane_x: [f32; 2],
    cols: [f32; 3],
    mid: f32,
    energy: f32,
    /// Thins every ribbon when the window is too short for them all.
    shrink: f32,
    rng: u64,
}

fn ease(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}
/// Ribbon thickness. Logarithmic, so a trickle and a torrent both read.
fn thickness(bps: f32) -> f32 {
    if bps < 1.0 { 0.0 } else { 1.35 * (1.0 + bps / 250.0).log2() }
}
fn rgb(cls: u8) -> [f32; 3] {
    let c = CLASSES[cls as usize].color;
    [c.r(), c.g(), c.b()].map(|v| (v as f32 / 255.0).powf(1.35))
}

/// Point and unit direction on a cubic curve.
fn bezier(s: &[f32; 8], t: f32) -> ([f32; 2], [f32; 2]) {
    let q = 1.0 - t;
    let (a, b, c, d) = (q * q * q, 3.0 * q * q * t, 3.0 * q * t * t, t * t * t);
    let (e, f, g) = (3.0 * q * q, 6.0 * q * t, 3.0 * t * t);
    let p = [0, 1].map(|i| a * s[i] + b * s[2 + i] + c * s[4 + i] + d * s[6 + i]);
    let v = [0, 1].map(|i| e * (s[2 + i] - s[i]) + f * (s[4 + i] - s[2 + i]) + g * (s[6 + i] - s[4 + i]));
    let l = v[0].hypot(v[1]).max(1e-3);
    (p, [v[0] / l, v[1] / l])
}

fn orbit_radius(ms: f32) -> f32 {
    if ms <= 0.0 { 1.2 } else { (0.42 + 0.27 * (ms.max(0.5) * 1.2).log10()).clamp(0.4, 1.06) }
}

impl Scene {
    pub fn new() -> Self {
        Scene {
            view: 0, raw: [1.0, 0.0, 0.0], mix: [1.0, 0.0, 0.0], focus: None, hover: None, yaw: 0.5, pitch: 0.5, zoom: 1.0,
            dragging: false, reveal: [1.0; 4], shown: [1.0; 4], time: 0.0, w: 1.0, h: 1.0, since_cast: 1.0, nodes: vec![],
            wires: vec![], order: Default::default(), cast_of: vec![], particles: vec![], center: [0.0; 2], radius: 1.0,
            lane_h: 40.0, lane_x: [0.0; 2], cols: [0.0; 3], mid: 0.0, energy: 0.0, shrink: 1.0, rng: 0x9e37_79b9_7f4a_7c15,
        }
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.wires.clear();
        self.particles.clear();
        self.cast_of.clear();
        self.order = Default::default();
        self.since_cast = 1.0;
        (self.focus, self.hover) = (None, None);
    }
    pub fn recast(&mut self) {
        self.since_cast = 1.0;
    }
    pub fn drop_particles(&mut self) {
        self.particles.clear();
    }
    #[cfg_attr(not(feature = "offscreen"), allow(dead_code))]
    pub fn particle_count(&self) -> usize {
        self.particles.len()
    }
    /// Is anything moving that deserves full frame rate?
    pub fn busy(&self) -> bool {
        !self.particles.is_empty() || self.raw[self.view] < 1.0 || self.view == 1 || self.dragging
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    fn wire_pick(&self, w: &Wire) -> Pick {
        Pick::Wire(self.nodes[w.a].name.clone(), self.nodes[w.g].name.clone(), self.nodes[w.h].name.clone(), w.cls)
    }

    fn in_focus(&self, f: &Option<Pick>, w: &Wire) -> bool {
        match f {
            None => true,
            Some(Pick::Node(c, n)) => {
                let x = &self.nodes[[w.a, w.g, w.h][*c as usize]];
                x.name == *n
            }
            Some(Pick::Wire(a, g, h, c)) => {
                w.cls == *c && self.nodes[w.a].name == *a && self.nodes[w.g].name == *g && self.nodes[w.h].name == *h
            }
        }
    }

    pub fn node(&self, col: Col, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.col == col && n.name == name)
    }
    /// The links behind a selection.
    pub fn links_of(&self, p: &Pick) -> Option<Vec<usize>> {
        match p {
            Pick::Node(c, n) => self.node(*c, n).filter(|n| n.live).map(|n| n.links.clone()),
            Pick::Wire(..) => self.wires.iter().find(|w| w.live && self.wire_pick(w) == *p).map(|w| w.links.clone()),
        }
    }

    // ---- What is on stage ------------------------------------------------------

    /// Choose nodes and wires from current traffic. Called a few times a second.
    fn cast(&mut self, m: &mut Model, filter: &Filter) {
        let t = m.now();
        let mut score: [HashMap<String, f64>; 2] = Default::default();
        let mut on = vec![];
        for i in 0..m.links.len() {
            m.links[i].wire = None;
            let l = &m.links[i];
            if t - l.m.last > QUIET_AFTER || !m.shows(filter, l) || filter.mask(&l.m.n).iter().all(|&x| x == 0) {
                continue;
            }
            on.push(i);
            let r = filter.rate(l.m.rate(t));
            let heat = (1.0 + r[0] + r[1]).log2() * 2.0 + (1.0 + l.m.bytes() as f64).log2() - (t - l.m.last) / 4000.0;
            for (s, name, col) in [(0, &l.app, Col::App), (1, &l.site, Col::Site)] {
                // Being on stage already counts for something, so nodes do not flicker.
                let here = self.nodes.iter().any(|n| n.live && n.col == col && n.name == *name);
                let v = heat + if here { 6.0 } else { 0.0 };
                let e = score[s].entry(name.clone()).or_insert(f64::MIN);
                *e = e.max(v);
            }
        }
        let room = (((self.h - 170.0) / 40.0) as usize).max(4);
        let pick = |s: &HashMap<String, f64>, max: usize| -> HashSet<String> {
            if s.len() <= max {
                return s.keys().cloned().collect();
            }
            let mut v: Vec<_> = s.iter().collect();
            v.sort_by(|a, b| b.1.total_cmp(a.1));
            v.into_iter().take(max - 1).map(|x| x.0.clone()).collect()
        };
        let keep = [pick(&score[0], room.min(12)), pick(&score[1], room.min(16))];
        let spare = [score[0].len() - keep[0].len(), score[1].len() - keep[1].len()];

        // Indices are about to change, so note wires by the names at their ends.
        let keys: Vec<_> = self
            .wires
            .iter()
            .map(|w| (tag(&self.nodes[w.a]), tag(&self.nodes[w.g]), tag(&self.nodes[w.h]), w.cls))
            .collect();
        let mut old: BTreeMap<(Col, String), Node> =
            std::mem::take(&mut self.nodes).into_iter().map(|n| ((n.col, tag(&n)), n)).collect();
        let mut old_wires: HashMap<(String, String, String, u8), Wire> = std::mem::take(&mut self.wires)
            .into_iter()
            .zip(keys)
            .map(|(w, k)| (k, w))
            .collect();
        let mut index: HashMap<(Col, String), usize> = HashMap::new();
        let mut nodes: Vec<Node> = vec![];
        let mut get = |nodes: &mut Vec<Node>, col: Col, name: &str, more: usize| -> usize {
            let key = (col, if more > 0 { "+".to_string() } else { name.to_string() });
            if let Some(&i) = index.get(&key) {
                return i;
            }
            let mut n = old.remove(&key).unwrap_or_else(|| Node::new(col));
            n.name = if more > 0 { format!("{more} more") } else { name.into() };
            n.more = more;
            n.live = true;
            n.links.clear();
            nodes.push(n);
            index.insert(key, nodes.len() - 1);
            nodes.len() - 1
        };
        let mut wires: Vec<Wire> = vec![];
        let mut wire_at: HashMap<(usize, usize, usize, u8), usize> = HashMap::new();
        for i in on {
            let (app, site, via, cls) = {
                let l = &m.links[i];
                (l.app.clone(), l.site.clone(), m.via(l.via).to_string(), l.cls)
            };
            let a = get(&mut nodes, Col::App, &app, if keep[0].contains(&app) { 0 } else { spare[0] });
            let g = get(&mut nodes, Col::Gate, &via, 0);
            let h = get(&mut nodes, Col::Site, &site, if keep[1].contains(&site) { 0 } else { spare[1] });
            for n in [a, g, h] {
                nodes[n].links.push(i);
            }
            let w = match wire_at.get(&(a, g, h, cls)) {
                Some(&w) => w,
                None if wires.len() >= MAX_WIRES => continue,
                None => {
                    let key = (tag(&nodes[a]), tag(&nodes[g]), tag(&nodes[h]), cls);
                    let mut w = old_wires.remove(&key).unwrap_or_else(|| Wire::new(cls, self.rand()));
                    (w.a, w.g, w.h, w.live) = (a, g, h, true);
                    w.links.clear();
                    wires.push(w);
                    wire_at.insert((a, g, h, cls), wires.len() - 1);
                    wires.len() - 1
                }
            };
            wires[w].links.push(i);
            m.links[i].wire = Some(w);
        }
        // Let what left the stage fade out.
        for (key, mut n) in old {
            if n.alpha > 0.01 {
                n.live = false;
                nodes.push(n);
                index.insert(key, nodes.len() - 1);
            }
        }
        let find = |col, t: &String| index.get(&(col, t.clone())).copied();
        for ((a, g, h, _), mut w) in old_wires {
            if w.alpha < 0.01 || wires.len() >= MAX_WIRES {
                continue;
            }
            if let (Some(a), Some(g), Some(h)) = (find(Col::App, &a), find(Col::Gate, &g), find(Col::Site, &h)) {
                (w.a, w.g, w.h, w.live) = (a, g, h, false);
                wires.push(w);
            }
        }

        for n in nodes.iter_mut().filter(|n| n.live) {
            let mut best = 0f32;
            let mut by = [0u64; 6];
            for &l in &n.links {
                let l = &m.links[l];
                by[l.cls as usize] += l.m.bytes() + 1;
                for f in l.flows.iter().filter_map(|f| m.flows.get(f)) {
                    if f.info.rtt > 0.0 && (best == 0.0 || f.info.rtt < best) {
                        best = f.info.rtt;
                    }
                }
            }
            n.rtt = if n.col == Col::Site { best } else { 0.0 };
            n.cls = (0..6).max_by_key(|&i| by[i]).unwrap() as u8;
            let plain = by[NOT_LOCKED as usize] > 0;
            n.unlocked = match (plain, by.iter().filter(|b| **b > 0).count()) {
                (true, 1) => "not locked",
                (true, _) => "partly not locked",
                _ => "",
            };
        }
        self.nodes = nodes;
        self.wires = wires;

        // Reorder only when the cast changes, so things stay where you left them.
        let mut cast: Vec<(Col, String)> = self.nodes.iter().filter(|n| n.live).map(|n| (n.col, tag(n))).collect();
        cast.sort();
        if cast != self.cast_of {
            self.cast_of = cast;
            let total: Vec<u64> = self.nodes.iter().map(|n| n.links.iter().map(|&l| m.links[l].m.bytes()).sum()).collect();
            for col in [Col::Gate, Col::App, Col::Site] {
                // Keep to the side of the gate used, then near the apps that use
                // it, so that fewer lines cross.
                let pull = |n: usize| {
                    let (mut sum, mut count) = (0.0, 0.0f32);
                    for w in self.wires.iter().filter(|w| w.live && [w.a, w.h].contains(&n)) {
                        sum += self.nodes[w.g].i as f32 * 100.0 + if col == Col::Site { self.nodes[w.a].i as f32 } else { 0.0 };
                        count += 1.0;
                    }
                    sum / count.max(1.0)
                };
                let mut v: Vec<usize> = (0..self.nodes.len()).filter(|&i| self.nodes[i].live && self.nodes[i].col == col).collect();
                v.sort_by(|&a, &b| {
                    self.nodes[a].more.cmp(&self.nodes[b].more).then(pull(a).total_cmp(&pull(b))).then(total[b].cmp(&total[a]))
                });
                for (i, &n) in v.iter().enumerate() {
                    self.nodes[n].i = i;
                }
            }
        }
        for col in [Col::App, Col::Gate, Col::Site] {
            let mut v: Vec<usize> = (0..self.nodes.len()).filter(|&i| self.nodes[i].live && self.nodes[i].col == col).collect();
            v.sort_by_key(|&i| self.nodes[i].i);
            self.order[col as usize] = v;
        }
    }

    // ---- Motion ------------------------------------------------------------------

    /// A tick of traffic on a link becomes packets in flight.
    fn launch(&mut self, link: usize, c: &Counts) {
        for up in [true, false] {
            let (b, n) = if up { (c[0], c[1]) } else { (c[2], c[3]) };
            if n == 0 {
                continue;
            }
            let mut k = if n <= 4 { n as usize } else { ((4.0 + ((n - 4) as f32).sqrt() * 1.5) as usize).min(14) };
            let free = 1.0 - self.particles.len() as f32 / MAX_PARTICLES as f32;
            if free < 0.3 {
                k = if self.rand() < free * 3.0 { k.div_ceil(3) } else { 0 };
            }
            let each = b as f32 / n as f32;
            let size = 1.5 + 0.42 * (1.0 + each / 40.0).log2() + 0.3 * (n as f32 / k.max(1) as f32).log2();
            for _ in 0..k {
                let p = Particle { link, up, s: -self.rand() * 0.05, v: 0.40 + self.rand() * 0.14, lane: self.rand(), size };
                self.particles.push(p);
            }
        }
    }

    fn project(&self, p: [f32; 3]) -> [f32; 3] {
        let ((sy, cy), (sp, cp)) = (self.yaw.sin_cos(), self.pitch.sin_cos());
        let (x, z0) = (p[0] * cy - p[2] * sy, p[0] * sy + p[2] * cy);
        let (y, z) = (p[1] * cp - z0 * sp, p[1] * sp + z0 * cp);
        let k = 2.6 / (2.6 + z);
        let r = self.radius * self.zoom;
        [self.center[0] + x * k * r, self.center[1] - y * k * r, k]
    }

    /// Advance everything by dt seconds. `pace` is the playback rate.
    pub fn update(&mut self, m: &mut Model, filter: &Filter, size: [f32; 2], dt: f32, pace: f32) {
        [self.w, self.h] = size;
        self.time += dt;
        self.since_cast += dt;
        if self.since_cast > 0.25 {
            self.since_cast = 0.0;
            self.cast(m, filter);
        }
        for (l, c) in std::mem::take(&mut m.fresh) {
            if m.shows(filter, &m.links[m.current(l)]) {
                self.launch(l, &filter.mask(&c));
            }
        }
        let t = m.now();
        let glide = |k: f32| 1.0 - (-dt * k).exp();

        // Ease between layouts, and through the tour.
        for i in 0..3 {
            let to = (i == self.view) as u8 as f32;
            self.raw[i] += (to - self.raw[i]).clamp(-dt * 1.25, dt * 1.25);
            self.mix[i] = ease(self.raw[i]);
        }
        let sum: f32 = self.mix.iter().sum();
        self.mix = self.mix.map(|x| x / sum.max(1e-3));
        for i in 0..4 {
            self.shown[i] += (self.reveal[i] - self.shown[i]) * glide(3.0);
        }
        let [mc, mo, mr] = self.mix;
        if self.view == 1 && !self.dragging && self.hover.is_none() {
            self.yaw += dt * 0.06 * pace;
        }

        // Stage geometry.
        let (w, h) = (self.w, self.h);
        let (top, bot) = (104.0, h - 24.0);
        let (mid, tall) = ((top + bot) / 2.0, (bot - top).max(80.0));
        let narrow = w < 900.0;
        let xa = if narrow { 135.0 } else { (w * 0.17).clamp(170.0, 300.0) };
        let xh = w - if narrow { 180.0 } else { (w * 0.2).clamp(220.0, 340.0) };
        let hx = xa + (xh - xa) * 0.45;
        (self.cols, self.mid) = ([xa, hx, xh], mid);
        self.radius = (w * 0.4).min(tall * 0.72);
        self.center = [w / 2.0, mid + self.radius * 0.1];
        self.lane_x = [if narrow { 180.0 } else { 260.0 }, w - 76.0];

        // Ribbon widths follow live rates.
        let mut energy = 0.0;
        let focus = self.hover.clone().or(self.focus.clone());
        let lit: Vec<bool> = self.wires.iter().map(|w| self.in_focus(&focus, w)).collect();
        for (w, lit) in self.wires.iter_mut().zip(&lit) {
            let mut r = [0f32; 2];
            if w.live {
                for &l in &w.links {
                    let q = filter.rate(m.links[l].m.rate(t));
                    r = [r[0] + q[0] as f32, r[1] + q[1] as f32];
                }
            }
            w.bps = r;
            for i in 0..2 {
                w.w[i] += (thickness(r[i]) - w.w[i]) * glide(5.0);
                w.ph[i] = (w.ph[i] + dt * pace * (0.35 + w.w[i] * 0.09)) % 4096.0;
            }
            w.width = ((w.w[0] + w.w[1]) * self.shrink).max(if w.live { 1.3 } else { 0.0 });
            let to = if !w.live { 0.0 } else if !lit { 0.1 } else if w.width > 2.0 { 1.0 } else { 0.55 };
            w.alpha += (to - w.alpha) * glide(7.0);
            energy += r[0] + r[1];
        }
        self.energy += ((1.0 + energy / 2000.0).log10() / 4.0).clamp(0.0, 1.0) * glide(3.0) - self.energy * glide(3.0);

        // Flow layout: stack ribbons at each node and through the gates.
        let key = |s: &Self, w: usize| {
            let w = &s.wires[w];
            [s.nodes[w.a].i, s.nodes[w.g].i, s.nodes[w.h].i, w.cls as usize]
        };
        let sorted = |s: &Self, f: fn([usize; 4]) -> [usize; 4]| {
            let mut v: Vec<usize> = (0..s.wires.len()).collect();
            v.sort_by_key(|&w| f(key(s, w)));
            v
        };
        let mut tight = 1f32;
        for (col, by) in [
            (Col::App, sorted(self, |[a, g, h, c]| [a, g, h, c])),
            (Col::Gate, sorted(self, |[a, g, h, c]| [g, h, a, c])),
            (Col::Site, sorted(self, |[a, g, h, c]| [h, g, a, c])),
        ] {
            let c = col as usize;
            let end = |w: &Wire| [w.a, w.g, w.h][c];
            for n in self.nodes.iter_mut().filter(|n| n.col == col) {
                n.tall = 0.0;
            }
            for w in &self.wires {
                self.nodes[end(w)].tall += w.width + 2.0;
            }
            let list = self.order[c].clone();
            let gate = col == Col::Gate;
            // Gates carry their name on top, so leave room for it.
            let (floor, least, most, name) = if gate { (44.0, 8.0, 60.0, 44.0) } else { (24.0, 6.0, 60.0, 0.0) };
            let count = list.len().max(1) as f32;
            let size = |n: &Node| (n.tall + if gate { 24.0 } else { 0.0 }).max(floor);
            let need: f32 = list.iter().map(|&n| size(&self.nodes[n])).sum();
            let gap = ((tall - need) / count - name).clamp(least, most);
            let fit = ((tall - (gap + name) * count) / need.max(1.0)).clamp(0.2, 1.0);
            if !gate {
                tight = tight.min((tall - 14.0 * count) * self.shrink / need.max(1.0));
            }
            let mut y = mid - (need * fit + (gap + name) * count) / 2.0 + gap / 2.0;
            for &n in &list {
                let n = &mut self.nodes[n];
                let bx = size(n) * fit;
                let to = y + name + bx / 2.0;
                n.half = if gate { bx / 2.0 } else { 0.0 };
                n.cy = Some(n.cy.map_or(to, |c| c + (to - c) * glide(5.0)));
                y += name + bx + gap;
            }
            for n in self.nodes.iter_mut().filter(|n| n.col == col) {
                n.slot = n.cy.unwrap_or(mid) - n.tall * if gate { fit } else { 1.0 } / 2.0;
            }
            for w in by {
                let w = &mut self.wires[w];
                let n = &mut self.nodes[[w.a, w.g, w.h][c]];
                let k = if gate { fit } else { 1.0 };
                w.y[c] = n.slot + (w.width / 2.0 + 1.0) * k;
                n.slot += (w.width + 2.0) * k;
                if gate {
                    w.hub_w = w.width * k;
                }
            }
        }

        self.shrink += (tight.clamp(0.25, 1.0) - self.shrink) * glide(4.0);

        // Place nodes: a blend of where each layout wants them.
        self.lane_h = (tall / self.order[2].len().max(1) as f32).min(64.0);
        let counts = [0, 1, 2].map(|c| self.order[c].len().max(1) as f32);
        let oc = self.center;
        for n in 0..self.nodes.len() {
            let nd = &mut self.nodes[n];
            let c = nd.col as usize;
            let app = nd.col == Col::App;
            let ang = nd.i as f32 / counts[c] * std::f32::consts::TAU + if app { 0.4 } else { 0.0 };
            let a = nd.ang.map_or(ang, |a| a + (ang - a) * glide(4.0));
            let ly = mid + (nd.i as f32 - (counts[c] - 1.0) / 2.0) * self.lane_h;
            let ly = nd.ly.map_or(ly, |l| l + (ly - l) * glide(5.0));
            let r = if app { 0.22 } else { orbit_radius(nd.rtt) };
            let r = nd.r.map_or(r, |q| q + (r - q) * glide(3.0));
            (nd.ang, nd.ly, nd.r) = (Some(a), Some(ly), Some(r));
            nd.p3 = [a.cos() * r, if app { 0.0 } else { (a * 3.0 + 1.0).sin() * 0.14 }, a.sin() * r];
            let o = if nd.col == Col::Gate { [oc[0], oc[1], 1.0] } else { self.project(self.nodes[n].p3) };
            let linked = match &focus {
                None => true,
                Some(Pick::Node(c, name)) if *c == self.nodes[n].col && *name == self.nodes[n].name => true,
                _ => self.wires.iter().zip(&lit).any(|(w, l)| *l && w.live && [w.a, w.g, w.h].contains(&n)),
            };
            let nd = &mut self.nodes[n];
            nd.k = o[2];
            let lane = [self.lane_x[0] - 60.0, self.lane_x[1], self.lane_x[0]][c];
            nd.x = mc * self.cols[c] + mo * o[0] + mr * lane;
            nd.y = mc * nd.cy.unwrap_or(mid) + mo * o[1] + mr * if nd.col == Col::Site { ly } else { mid };
            (nd.up, nd.down) = (0.0, 0.0);
            if nd.live {
                for &l in &nd.links {
                    let q = filter.rate(m.links[l].m.rate(t));
                    nd.up += q[0] as f32;
                    nd.down += q[1] as f32;
                }
            }
            nd.size += (6.0 + thickness(nd.up + nd.down) * 0.42 - nd.size) * glide(4.0);
            nd.energy *= (-dt * 3.2).exp();
            nd.lit = linked;
            let to = if !nd.live { 0.0 } else if linked { 1.0 } else { 0.22 };
            nd.alpha += (to - nd.alpha) * glide(6.0);
            nd.ripple = nd.ripple.map(|r| r + dt * 0.9).filter(|r| *r < 1.0);
        }

        // Ribbon paths.
        for i in 0..self.wires.len() {
            let w = &self.wires[i];
            let (a, h) = (&self.nodes[w.a], &self.nodes[w.h]);
            let p = h.p3;
            let lift = self.project([p[0] * 0.62, p[1] * 0.6 + 0.2 * h.r.unwrap_or(1.0), p[2] * 0.62]);
            let gx = mc * hx + mo * oc[0] + mr * self.lane_x[1];
            let gy = mc * w.y[1] + mo * oc[1] + mr * h.ly.unwrap_or(mid);
            let ay = a.y + mc * (w.y[0] - a.cy.unwrap_or(mid));
            let zy = h.y + mc * (w.y[2] - h.cy.unwrap_or(mid));
            let (c1, c2, flat) = ((hx - xa) * 0.5, (xh - hx) * 0.5, mc + mr);
            let s = [
                [
                    a.x, ay,
                    flat * (a.x + c1) + mo * (a.x * 0.6 + oc[0] * 0.4), flat * ay + mo * (a.y * 0.6 + oc[1] * 0.4 - 12.0),
                    flat * (gx - c1) + mo * (a.x * 0.25 + oc[0] * 0.75), flat * gy + mo * (a.y * 0.25 + oc[1] * 0.75 - 8.0),
                    gx, gy,
                ],
                [
                    gx, gy,
                    flat * (gx + c2) + mo * (oc[0] * 0.65 + lift[0] * 0.35), flat * gy + mo * (oc[1] * 0.65 + lift[1] * 0.35),
                    flat * (h.x - c2) + mo * lift[0], flat * zy + mo * lift[1],
                    h.x, zy,
                ],
            ];
            self.wires[i].s = s;
        }

        // Packets.
        let mut ps = std::mem::take(&mut self.particles);
        ps.retain_mut(|p| {
            p.link = m.current(p.link);
            p.s += dt * pace * p.v;
            if p.s >= 1.0 {
                if let Some(w) = m.links[p.link].wire {
                    let n = if p.up { self.wires[w].h } else { self.wires[w].a };
                    self.nodes[n].energy = (self.nodes[n].energy + 0.12).min(1.0);
                }
            }
            p.s < 1.0
        });
        self.particles = ps;
    }

    // ---- Output ------------------------------------------------------------------

    pub fn picture(&self, m: &Model, filter: &Filter) -> Picture {
        let [mc, mo, mr] = self.mix;
        let mut pic = Picture { w: self.w, h: self.h, time: self.time, ..Default::default() };
        let split = |w: &Wire| if w.w[0] + w.w[1] > 0.2 { w.w[0] / (w.w[0] + w.w[1]) } else { 0.5 };
        for w in &self.wires {
            let c = rgb(w.cls);
            let body = w.width * (1.0 - mo * 0.45);
            let hub_w = (w.hub_w * (1.0 - mo) + body * mo * 0.3).max(0.5);
            for (i, (a, b)) in [(body, hub_w), (hub_w, body)].into_iter().enumerate() {
                let seen = if i == 0 { self.shown[0].min(self.shown[1]) } else { self.shown[2] };
                // Distance is about places, so the app half of each ribbon goes away.
                let alpha = w.alpha * (1.0 - mr) * seen * (1.0 - mo * if i == 0 { 1.0 } else { 0.4 });
                if alpha < 0.01 {
                    continue;
                }
                let s = &w.s[i];
                pic.ribbons.extend_from_slice(s);
                let len = (s[6] - s[0]).hypot(s[7] - s[1]) * 1.1;
                pic.ribbons.extend_from_slice(&[a, b, split(w), len, c[0], c[1], c[2], alpha, w.ph[0], w.ph[1], w.seed, i as f32]);
            }
        }
        debug_assert_eq!(pic.ribbons.len() % RIBBON, 0);

        let sprites = &mut pic.sprites;
        let mut put = |x: f32, y: f32, d: [f32; 2], len: f32, size: f32, kind: f32, alpha: f32, c: [f32; 3], extra: f32| {
            if sprites.len() < MAX_SPRITES * SPRITE {
                sprites.extend_from_slice(&[x, y, d[0], d[1], len, size, kind, alpha, c[0], c[1], c[2], extra]);
            }
        };

        if mr < 0.99 && self.shown[3] > 0.01 {
            // Share out the light, so heavy traffic stays coloured instead of white.
            let exposure = self.shown[3] / (1.0 + self.particles.len() as f32 / 1800.0);
            for p in &self.particles {
                let Some(w) = m.links[p.link].wire.map(|w| &self.wires[w]) else { continue };
                if p.s < 0.0 {
                    continue;
                }
                let s = if p.up { p.s } else { 1.0 - p.s };
                let first = s < 0.5;
                let u = if first { s * 2.0 } else { s * 2.0 - 1.0 };
                let (pos, d) = bezier(&w.s[if first { 0 } else { 1 }], u);
                let k = split(w);
                let across = if p.up { p.lane * k } else { k + p.lane * (1.0 - k) } - 0.5;
                let near = ease(if first { u } else { 1.0 - u });
                let off = across * (w.width + (w.hub_w - w.width) * near) * 0.86 * (1.0 - mo * 0.45);
                // In Distance every path meets at the core, so dim packets near it.
                let core = (1.0 - mo * 0.9 * near * near) * (1.0 - mo * if first { 1.0 } else { 0.1 });
                let fade = (p.s * 14.0).min((1.0 - p.s) * 14.0).min(1.0) * w.alpha * (1.0 - mr) * exposure * core;
                let dir = if p.up { 1.0 } else { -1.0 };
                put(pos[0] - d[1] * off, pos[1] + d[0] * off, [d[0] * dir, d[1] * dir], TRAIL, p.size, 0.0, fade, rgb(w.cls), 0.0);
            }
        }

        if mr > 0.01 {
            let t = m.now();
            let [x0, now] = self.lane_x;
            let half = (self.lane_h / 2.0 - 5.0).max(5.0);
            let scale = |b: u64| half * ((1.0 + b as f32 / 40.0).log2() / 13.0).powf(1.7).clamp(0.16, 1.0) / 2.0;
            for k in &m.marks {
                let Some(w) = m.links[m.current(k.link)].wire.map(|w| &self.wires[w]) else { continue };
                let age = ((t - k.t) / RHYTHM) as f32;
                if !(0.0..=1.0).contains(&age) {
                    continue;
                }
                let (x, y) = (now - age * (now - x0 - 24.0), self.nodes[w.h].y);
                let lit = if w.alpha > 0.3 { 1.0 } else { w.alpha };
                let glow = (0.75 + 1.1 * (-age * 40.0).exp()) * ((1.0 - age) * 8.0).min(1.0) * mr * lit;
                let c = filter.mask(&k.c);
                if c[1] > 0 {
                    put(x, y + 1.0 + scale(c[0]), [1.0, 0.0], 1.1, scale(c[0]), 3.0, glow, rgb(w.cls), 0.0);
                }
                if c[3] > 0 {
                    put(x, y - 1.0 - scale(c[2]), [1.0, 0.0], 1.1, scale(c[2]), 3.0, glow, rgb(w.cls), 0.0);
                }
            }
        }

        for n in &self.nodes {
            let c = n.col as usize;
            let alpha = n.alpha * self.shown[c] * [mc, mc, 1.0 - mr * 0.6][c];
            if alpha < 0.01 {
                continue;
            }
            if n.col == Col::Gate {
                let e = ((1.0 + (n.up + n.down) / 2000.0).log10() / 4.0).clamp(0.0, 1.0);
                pic.hubs.push(Hub { x: n.x, y: n.y, a: 7.0 + e * 5.0, b: n.half, round: 0.0, energy: e, alpha });
                continue;
            }
            let size = n.size * (1.0 + mo * (n.k - 1.0)) * (1.0 - mr * 0.5);
            let color = if n.col == Col::App { MINT } else { rgb(n.cls) };
            put(n.x, n.y, [1.0, 0.0], 0.0, size, 1.0, alpha, color, n.energy);
            if let Some(r) = n.ripple {
                put(n.x, n.y, [1.0, 0.0], 0.0, 26.0, 2.0, alpha * 0.9, MINT, r);
            }
        }
        let z = 22.0 * self.zoom;
        pic.hubs.push(Hub { x: self.center[0], y: self.center[1], a: z, b: z, round: 1.0, energy: self.energy, alpha: mo });
        pic.hubs.push(Hub { x: self.lane_x[1], y: self.mid, a: 1.2, b: (self.h - 128.0) / 2.0, round: 0.0, energy: 0.2, alpha: mr * 0.28 });
        pic
    }

    /// Names, rates and guides, drawn over the picture.
    pub fn labels(&mut self, p: &Painter, o: Pos2) {
        let [mc, mo, mr] = self.mix;
        let bold = FontFamily::Name("bold".into());
        let halo = Color32::from_rgb(6, 16, 13);
        let text = |x: f32, y: f32, a: Align2, s: &str, size: f32, fam: &FontFamily, c: Color32, alpha: f32| -> Rect {
            let g = p.layout_no_wrap(s.to_owned(), FontId::new(size, fam.clone()), Color32::PLACEHOLDER);
            let r = a.anchor_size(o + vec2(x, y), g.size());
            for d in [vec2(1.0, 1.0), vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(-1.0, -1.0)] {
                p.galley(r.min + d, g.clone(), halo.gamma_multiply(alpha * 0.7));
            }
            p.galley(r.min, g, c.gamma_multiply(alpha));
            r
        };
        let sans = FontFamily::Proportional;
        if mo > 0.05 {
            self.rings(p, o, mo);
        }
        if mr > 0.05 {
            self.lanes(p, o, mr);
        }
        if mc > 0.5 && !self.nodes.is_empty() {
            let a = (mc - 0.5) * 2.0;
            for (i, (s, al)) in [("YOUR APPS", Align2::RIGHT_CENTER), ("GO OUT THROUGH", Align2::CENTER_CENTER), ("TO THESE PLACES", Align2::LEFT_CENTER)].into_iter().enumerate() {
                let x = self.cols[i] + [12.0, 0.0, -12.0][i];
                text(x, 82.0, al, s, 11.0, &bold, FAINT, a * self.shown[i]);
            }
        }

        let orbit = mo > 0.5;
        let settled = (mc.max(mo).max(mr) - 0.5).abs() * 2.0;
        let mut taken: Vec<Rect> = vec![];
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.nodes[a], &self.nodes[b]);
            b.lit.cmp(&a.lit).then((b.up + b.down).total_cmp(&(a.up + a.down)))
        });
        for i in order {
            let n = &self.nodes[i];
            let c = n.col as usize;
            // Labels dip out mid-morph, when neither layout's placement suits.
            let alpha = n.alpha * settled * self.shown[c] * [mc, mc, 1.0][c];
            if alpha < 0.03 || !n.live {
                self.nodes[i].bx = Rect::NOTHING;
                continue;
            }
            let bps = (n.up + n.down) as f64;
            let rate = if bps > 50.0 { speed(bps) } else { "quiet".into() };
            let sub = match (n.unlocked, n.col) {
                ("", _) | (_, Col::App | Col::Gate) => rate,
                (u, _) if bps > 50.0 && !orbit => format!("{rate}, {u}"),
                (u, _) => u.into(),
            };
            let r = n.size + 10.0;
            let (x, y, al, room) = if n.col == Col::Gate {
                (n.x, n.y - n.half - 26.0, Align2::CENTER_CENTER, 230.0)
            } else if orbit {
                (n.x, n.y + r * n.k + 8.0, Align2::CENTER_CENTER, 170.0)
            } else if n.col == Col::App || mr > 0.5 {
                (n.x - r, n.y - 8.0, Align2::RIGHT_CENTER, n.x - r - 12.0)
            } else {
                (n.x + r, n.y - 8.0, Align2::LEFT_CENTER, self.w - n.x - r - 12.0)
            };
            let name = fit(p, &n.name, FontId::new(13.5, bold.clone()), room);
            if orbit {
                // In 3D labels can collide; the busier node keeps its label.
                let g = p.layout_no_wrap(name.clone(), FontId::new(13.5, bold.clone()), INK);
                let b = Rect::from_center_size(o + vec2(x, y + 8.0), vec2(g.size().x.max(60.0) + 8.0, 34.0));
                if taken.iter().any(|t| t.intersects(b)) {
                    self.nodes[i].bx = Rect::NOTHING;
                    continue;
                }
                taken.push(b);
            }
            let a = text(x, y, al, &name, 13.5, &bold, INK, alpha);
            let b = text(x, y + 16.0, al, &sub, 12.0, &sans, SOFT, alpha);
            self.nodes[i].bx = a.union(b).union(Rect::from_center_size(o + vec2(n.x, n.y), vec2(r * 2.0, r * 2.0))).translate(-o.to_vec2());
        }
        if orbit {
            text(self.center[0], self.center[1] - 22.0 * self.zoom - 16.0, Align2::CENTER_CENTER, "This computer", 12.5, &bold, INK, (mo - 0.5) * 2.0);
        }
    }

    fn rings(&self, p: &Painter, o: Pos2, alpha: f32) {
        let line = Color32::from_rgb(140, 200, 180);
        let mut guides = vec![(1.0, "next door (1 ms)"), (10.0, "close by (10 ms)"), (50.0, "some way off (50 ms)"), (200.0, "far away (200 ms)")];
        if self.order[2].iter().any(|&n| self.nodes[n].rtt == 0.0) {
            guides.push((0.0, "distance unknown"));
        }
        for (ms, name) in guides {
            let r = orbit_radius(ms);
            let pts: Vec<Pos2> = (0..=90)
                .map(|i| {
                    let a = i as f32 / 90.0 * std::f32::consts::TAU;
                    let q = self.project([a.cos() * r, 0.0, a.sin() * r]);
                    o + vec2(q[0], q[1])
                })
                .collect();
            let low = pts.iter().copied().fold(pts[0], |a, b| if b.y > a.y { b } else { a });
            p.add(eframe::egui::Shape::line(pts, Stroke::new(1.0_f32, line.gamma_multiply(alpha * 0.2))));
            p.text(low - vec2(0.0, 8.0), Align2::CENTER_CENTER, name, FontId::proportional(11.5), FAINT.gamma_multiply(alpha));
        }
    }

    fn lanes(&self, p: &Painter, o: Pos2, alpha: f32) {
        let [x, now] = self.lane_x;
        for &n in &self.order[2] {
            let y = self.nodes[n].y;
            p.hline(o.x + x + 24.0..=o.x + now, o.y + y, Stroke::new(1.0_f32, Color32::from_rgb(140, 200, 180).gamma_multiply(alpha * 0.13)));
        }
        let c = FAINT.gamma_multiply(alpha);
        for s in [0, 10, 20, 30] {
            let x = now - s as f32 / 30.0 * (now - x - 24.0);
            let name = if s == 0 { "now".into() } else { format!("{s} s ago") };
            p.text(o + vec2(x, 88.0), Align2::CENTER_CENTER, name, FontId::proportional(11.5), c);
        }
        if let Some(&n) = self.order[2].first().filter(|_| self.lane_h > 30.0) {
            for (s, d) in [("received", -9.0), ("sent", 9.0)] {
                p.text(o + vec2(now + 10.0, self.nodes[n].y + d), Align2::LEFT_CENTER, s, FontId::proportional(11.5), c);
            }
        }
    }

    /// What is under the pointer.
    pub fn pick(&self, at: Pos2) -> Option<Pick> {
        let lanes = self.mix[2] > 0.5;
        let seen = |n: &&Node| n.live && n.alpha * self.shown[n.col as usize] > 0.1 && (self.mix[0] > 0.5 || n.col == Col::Site);
        let near = |n: &Node| {
            let (dx, dy) = ((n.x - at.x).abs(), (n.y - at.y).abs());
            if n.col == Col::Gate { if dx < 18.0 && dy < n.half { 1.0 } else { f32::MAX } } else { dx.hypot(dy) - n.size - 10.0 }
        };
        let best = self.nodes.iter().filter(seen).map(|n| (near(n), n)).filter(|x| x.0 < 2.0).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1);
        if let Some(n) = best.or_else(|| self.nodes.iter().filter(seen).find(|n| n.bx.contains(at))) {
            return Some(Pick::Node(n.col, n.name.clone()));
        }
        if lanes {
            let n = self.order[2].iter().map(|&n| &self.nodes[n]).find(|n| (n.y - at.y).abs() < self.lane_h / 2.0)?;
            return (at.x > self.lane_x[0] && at.x < self.lane_x[1]).then(|| Pick::Node(Col::Site, n.name.clone()));
        }
        if self.shown[2] < 0.5 {
            return None;
        }
        let mut best = (6.0, None);
        for w in self.wires.iter().filter(|w| w.live) {
            for s in w.s.iter().skip((self.mix[1] > 0.5) as usize) {
                for i in 0..=24 {
                    let (q, _) = bezier(s, i as f32 / 24.0);
                    let d = (q[0] - at.x).hypot(q[1] - at.y) - w.width / 2.0 - 4.0;
                    if d < best.0 {
                        best = (d, Some(w));
                    }
                }
            }
        }
        best.1.map(|w| self.wire_pick(w))
    }

    pub fn columns(&self) -> [f32; 3] {
        self.cols
    }
}

/// How a node is remembered between casts: all overflow nodes are one.
fn tag(n: &Node) -> String {
    if n.more > 0 { "+".into() } else { n.name.clone() }
}

impl Node {
    fn new(col: Col) -> Self {
        Node {
            col, name: String::new(), more: 0, links: vec![], live: true, i: 0, cy: None, ly: None, ang: None, r: None,
            p3: [0.0; 3], k: 1.0, x: 0.0, y: 0.0, tall: 0.0, slot: 0.0, half: 30.0, size: 14.0, alpha: 0.0, energy: 0.0,
            lit: true, ripple: Some(0.0), rtt: 0.0, cls: 0, unlocked: "", up: 0.0, down: 0.0, bx: Rect::NOTHING,
        }
    }
}
impl Wire {
    fn new(cls: u8, seed: f32) -> Self {
        Wire {
            a: 0, g: 0, h: 0, cls, links: vec![], live: true, bps: [0.0; 2], w: [0.0; 2], width: 0.0, hub_w: 0.0,
            ph: [0.0; 2], alpha: 0.0, seed, y: [0.0; 3], s: [[0.0; 8]; 2],
        }
    }
}

fn fit(p: &Painter, s: &str, f: FontId, room: f32) -> String {
    let wide = |s: &str| p.layout_no_wrap(s.to_owned(), f.clone(), INK).size().x;
    if wide(s) <= room {
        return s.into();
    }
    let mut v: Vec<char> = s.chars().collect();
    while v.len() > 3 && wide(&(v.iter().collect::<String>() + "…")) > room {
        v.pop();
    }
    v.into_iter().collect::<String>() + "…"
}
