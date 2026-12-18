//! The window: controls, menus, explanations, tables and the timeline.

use crate::engine::{Engine, Kind, Msg, Place, Pkt};
use crate::gl::Renderer;
use crate::model::{Dir, Filter, Flow, Model};
use crate::scene::{Col, Pick, Scene, FAINT, INK, SOFT};
use crate::words::{self, bytes, millis, speed, CLASSES, NOT_LOCKED};
use crate::{demo, packets, parse};
use eframe::egui::{self, containers::menu::{MenuButton, MenuConfig}, *};
use eframe::{egui_glow, glow};
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const BASE: Color32 = Color32::from_rgb(0x07, 0x12, 0x0e);
const CARD: Color32 = Color32::from_rgb(0x0e, 0x1f, 0x1a);
const RAISED: Color32 = Color32::from_rgb(0x15, 0x2c, 0x25);
const HOVER: Color32 = Color32::from_rgb(0x1c, 0x3a, 0x30);
const CHOSEN: Color32 = Color32::from_rgb(0x1a, 0x52, 0x42);
const ACTION: Color32 = Color32::from_rgb(0x1d, 0x7a, 0x5d);
/// Checkboxes and the like, which must stand out from what they sit on.
const BOX: Color32 = Color32::from_rgb(0x2f, 0x54, 0x48);
const LINE: Color32 = Color32::from_rgb(0x1d, 0x35, 0x2d);
const BAR_IN: Color32 = Color32::from_rgb(0x8f, 0xe3, 0xc8);
const BAR_OUT: Color32 = Color32::from_rgb(0x4f, 0x8a, 0x78);

/// The tour builds the picture up one part at a time.
const TOUR: [(&str, &str, [f32; 4]); 5] = [
    ("Your apps", "On the left are the apps on this computer that are using the network right now.", [1.0, 0.0, 0.0, 0.0]),
    ("The way out", "Everything leaves through a gate: your Wi-Fi, your cable, or a VPN. Each one you use appears here.", [1.0, 1.0, 0.0, 0.0]),
    ("Where it goes", "On the right are the places they talk to. Follow a line to see which app uses what.", [1.0, 1.0, 1.0, 0.0]),
    ("Data on the move", "Each spark is data, like a parcel on a belt. Moving right, your computer is sending. Moving left, it is receiving. A wider line carries more.", [1.0; 4]),
    ("Just click", "Colours show what kind of traffic it is, explained at the bottom. Click any app, gate, line or place and it tells you what is going on.", [1.0; 4]),
];

pub enum Start {
    Live,
    Demo,
    File(PathBuf),
}

enum News {
    Toast(String),
    Open(PathBuf),
    Unlocked(Result<(), String>),
}

struct Row {
    flow: u32,
    link: usize,
    cls: u8,
    cells: [String; 10],
    sort: [f64; 10],
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Connections,
    Packets,
}

struct Inspect {
    pkt: Pkt,
    layers: Vec<parse::Layer>,
    data: Vec<u8>,
}

pub struct Ui {
    engine: Engine,
    pub model: Model,
    pub scene: Scene,
    renderer: Option<Arc<Mutex<Renderer>>>,
    pub filter: Filter,
    sel_links: Vec<usize>,
    history: Vec<[f32; 2]>,
    drawer: bool,
    tab: Tab,
    /// Show addresses, ports and protocol names too.
    technical: bool,
    sort: (usize, bool),
    rows: Vec<Row>,
    pkts: Vec<Pkt>,
    big_only: bool,
    inspect: Option<Inspect>,
    toast: Option<(String, Instant)>,
    tour: Option<usize>,
    help: bool,
    news: Option<(String, Instant)>,
    started: Instant,
    last: Instant,
    slow_tick: Instant,
    headline: (String, String),
    leader: Option<usize>,
    scrubbing: bool,
    unlocking: bool,
    permitted: bool,
    channel: (mpsc::Sender<News>, mpsc::Receiver<News>),
    save_settings: bool,
    logo: Option<TextureHandle>,
    pub stage: Rect,
}

fn settings_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    Some(base.join("wireSHREK").join("settings"))
}

pub fn style(ctx: &Context) {
    let mut f = FontDefinitions::empty();
    for (name, data) in [
        ("sans", &include_bytes!("../assets/Sans-Regular.ttf")[..]),
        ("bold", &include_bytes!("../assets/Sans-SemiBold.ttf")[..]),
        ("mono", &include_bytes!("../assets/Mono-Regular.ttf")[..]),
    ] {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(data)));
    }
    f.families.insert(FontFamily::Proportional, vec!["sans".into(), "mono".into()]);
    f.families.insert(FontFamily::Monospace, vec!["mono".into(), "sans".into()]);
    f.families.insert(FontFamily::Name("bold".into()), vec!["bold".into(), "sans".into()]);
    ctx.set_fonts(f);

    // On a struggling computer a click can span a stall. Count it all the same.
    ctx.options_mut(|o| o.input_options.max_click_duration = 5.0);
    ctx.set_theme(Theme::Dark);
    ctx.style_mut_of(Theme::Dark, |s| {
        let v = &mut s.visuals;
        *v = Visuals::dark();
        v.override_text_color = Some(INK);
        v.weak_text_color = Some(SOFT);
        v.panel_fill = BASE;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.window_corner_radius = 14.into();
        v.menu_corner_radius = 12.into();
        v.extreme_bg_color = Color32::from_rgb(0x0a, 0x18, 0x14);
        v.faint_bg_color = Color32::from_rgb(0x0b, 0x1a, 0x15);
        v.selection.bg_fill = CHOSEN;
        v.selection.stroke = Stroke::new(1.0_f32, INK);
        v.popup_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(120) };
        v.window_shadow = v.popup_shadow;
        let w = &mut v.widgets;
        for (s, fill) in [(&mut w.inactive, RAISED), (&mut w.hovered, HOVER), (&mut w.active, CHOSEN), (&mut w.open, HOVER)] {
            s.weak_bg_fill = fill;
            s.bg_fill = if fill == RAISED { BOX } else { fill };
            s.bg_stroke = Stroke::NONE;
            s.corner_radius = 9.into();
            s.expansion = 0.0;
            s.fg_stroke = Stroke::new(1.0_f32, INK);
        }
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        s.spacing.button_padding = vec2(11.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.menu_margin = Margin::same(10);
        s.spacing.scroll = style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 7.0;
        s.interaction.selectable_labels = false;
        for (t, size) in [(TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Small, 12.0), (TextStyle::Heading, 20.0)] {
            s.text_styles.insert(t, FontId::proportional(size));
        }
        s.text_styles.insert(TextStyle::Monospace, FontId::monospace(12.0));
    });
}

fn strong(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).font(FontId::new(size, FontFamily::Name("bold".into()))).color(INK)
}
fn soft(s: impl Into<String>) -> RichText {
    RichText::new(s).color(SOFT).size(13.0)
}
fn dot(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(11.0, 12.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 4.5, c);
}
/// A checkbox that looks like a box.
fn tick(ui: &mut egui::Ui, on: &mut bool, text: impl Into<String>) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for s in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            s.corner_radius = 4.into();
        }
        ui.checkbox(on, text.into())
    })
    .inner
}
fn action(s: &str) -> Button<'_> {
    Button::new(RichText::new(s).color(Color32::WHITE)).fill(ACTION)
}

impl Ui {
    pub fn new(gl: Option<&glow::Context>, engine: Engine, start: Start) -> Self {
        let mut toast = None;
        let renderer = gl.and_then(|gl| match Renderer::new(gl) {
            Ok(r) => Some(Arc::new(Mutex::new(r))),
            Err(e) => {
                eprintln!("wireSHREK: graphics: {e}");
                toast = Some(("The moving picture could not start on this graphics driver. Details still works.".to_string(), Instant::now()));
                None
            }
        });
        let saved = settings_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let now = Instant::now();
        let mut ui = Ui {
            engine, model: Model::new(), scene: Scene::new(), renderer, filter: Filter::default(), sel_links: vec![],
            history: vec![], drawer: false, tab: Tab::Connections, technical: saved.contains("technical=1"), sort: (9, false),
            rows: vec![], pkts: vec![], big_only: false, inspect: None, toast, tour: None, help: false, news: None, started: now,
            last: now, slow_tick: now - Duration::from_secs(9), headline: Default::default(), leader: None, scrubbing: false,
            unlocking: false, permitted: packets::permitted(), channel: mpsc::channel(), save_settings: true, logo: None, stage: Rect::NOTHING,
        };
        if !saved.contains("toured=1") {
            ui.go_tour(Some(0));
        }
        let r = match start {
            Start::Demo => {
                demo::run(ui.engine.clone());
                Ok(())
            }
            Start::File(p) => packets::file(ui.engine.clone(), &p),
            Start::Live if ui.permitted => packets::live(ui.engine.clone()).or_else(|_| ui.connections()),
            Start::Live => ui.connections(),
        };
        if let Err(e) = r {
            ui.say(e);
        }
        ui
    }

    /// For the off-screen driver: leave the person's own settings alone.
    #[cfg_attr(not(feature = "offscreen"), allow(dead_code))]
    pub fn forget_settings(&mut self) {
        self.save_settings = false;
        self.technical = false;
        self.go_tour(Some(0));
    }

    #[cfg_attr(not(feature = "offscreen"), allow(dead_code))]
    pub fn quality(&self) -> f32 {
        self.renderer.as_ref().map_or(0.0, |r| r.lock().unwrap().quality)
    }

    fn save(&self) {
        if let Some(p) = settings_path().filter(|_| self.save_settings) {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(p, format!("toured=1\ntechnical={}\n", self.technical as u8));
        }
    }

    fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    fn go_tour(&mut self, step: Option<usize>) {
        self.tour = step.filter(|s| *s < TOUR.len());
        self.scene.reveal = self.tour.map_or([1.0; 4], |s| TOUR[s].2);
        if step == Some(0) {
            self.scene.view = 0;
        }
        if self.tour.is_none() {
            self.save();
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn connections(&mut self) -> Result<(), String> {
        let src = crate::engine::Source { kind: Kind::Connections, ..Default::default() };
        let gen = self.engine.lock().begin(src, crate::net::addresses().into_keys().collect());
        let e = self.engine.clone();
        #[cfg(target_os = "linux")]
        std::thread::spawn(move || crate::sockets::run(e, gen, true));
        #[cfg(target_os = "macos")]
        std::thread::spawn(move || crate::nettop::run(e, gen, true));
        Ok(())
    }

    fn open(&mut self, p: PathBuf) {
        if let Err(e) = packets::file(self.engine.clone(), &p) {
            self.say(e);
        }
    }

    /// Run a file dialog. macOS insists on the main thread; elsewhere it must
    /// not block the picture.
    fn dialog(&self, f: impl FnOnce() -> Option<News> + Send + 'static) {
        let tx = self.channel.0.clone();
        let go = move || {
            if let Some(n) = f() {
                let _ = tx.send(n);
            }
        };
        if cfg!(target_os = "macos") {
            go();
        } else {
            std::thread::spawn(go);
        }
    }

    // ---- Each frame ---------------------------------------------------------------

    pub fn show(&mut self, ctx: &Context) {
        let now = Instant::now();
        let real = now - self.last;
        self.last = now;
        let dt = real.as_secs_f32().min(0.1);

        for m in self.engine.take() {
            if let Msg::Reset(_) = &m {
                self.scene.clear();
                self.filter = Filter::default();
                (self.inspect, self.leader, self.news) = (None, None, None);
                (self.rows, self.pkts, self.sel_links) = (vec![], vec![], vec![]);
                self.started = now;
                self.slow_tick = now - Duration::from_secs(9);
            }
            if let Msg::Source(s) = &m {
                if let Some(e) = &s.error {
                    if s.kind == Kind::Packets {
                        // Better the ordinary live view than an empty one.
                        self.say(format!("{e}. Showing live traffic without single packets instead."));
                        let _ = self.connections();
                        // Offer to set the permission up afresh.
                        self.permitted = false;
                    } else {
                        self.say(e.clone());
                    }
                }
                if s.cut && !s.loading {
                    self.say("This capture is very large, so only its first 3 million packets are shown.");
                }
            }
            self.model.apply(m);
        }
        while let Ok(n) = self.channel.1.try_recv() {
            match n {
                News::Toast(s) => self.say(s),
                News::Open(p) => self.open(p),
                News::Unlocked(r) => {
                    self.unlocking = false;
                    self.permitted = packets::permitted();
                    match r.and_then(|_| packets::live(self.engine.clone())) {
                        Ok(()) => self.say("Packet capture is on. You can now see single packets, and the real names of more places."),
                        Err(e) => self.say(e),
                    }
                }
            }
        }
        if let Some(p) = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone())) {
            self.open(p);
        }
        self.keys(ctx);

        let pace = if self.scrubbing { 0.0 } else { self.model.step(dt as f64) };
        let quiet = self.started.elapsed() < Duration::from_secs(5);
        for (a, s) in std::mem::take(&mut self.model.news) {
            // The opening crowd is not news.
            if !quiet && self.filter == Filter::default() {
                self.news = Some((format!("New: {a} connected to {s}"), now));
            }
        }
        if now - self.slow_tick > Duration::from_millis(500) {
            self.slow_tick = now;
            self.refresh(false);
        }

        let panel = |m| Frame::new().fill(BASE).inner_margin(m);
        TopBottomPanel::top("top").frame(panel(Margin::symmetric(14, 10))).show_separator_line(false).show(ctx, |ui| {
            self.top(ui);
            ui.add_space(2.0);
            self.filters(ui);
        });
        TopBottomPanel::bottom("bottom").frame(panel(Margin::symmetric(14, 10))).show_separator_line(false).show(ctx, |ui| {
            self.legend(ui);
            self.transport(ui);
        });
        if self.drawer {
            TopBottomPanel::bottom("drawer")
                .frame(panel(Margin::symmetric(14, 8)))
                .resizable(true)
                .default_height(330.0)
                .height_range(180.0..=(ctx.content_rect().height() - 420.0).max(200.0))
                .show(ctx, |ui| self.details(ui));
        }
        if self.scene.focus.is_some() {
            SidePanel::right("panel")
                .frame(Frame::new().fill(CARD).inner_margin(18))
                .exact_width(330.0)
                .resizable(false)
                .show_separator_line(false)
                .show(ctx, |ui| self.side(ui));
        }
        CentralPanel::default().frame(Frame::new()).show(ctx, |ui| self.picture(ui, dt, pace, real));
        self.overlays(ctx);

        // Full speed while things move, a gentle shimmer when quiet.
        if self.scene.busy() || ctx.input(|i| i.pointer.is_moving()) {
            ctx.request_repaint_after(Duration::from_millis(8));
        } else {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }

    fn keys(&mut self, ctx: &Context) {
        let typing = ctx.memory(|m| m.focused().is_some());
        let hit = |k| ctx.input(|i| i.key_pressed(k) && !i.modifiers.any());
        if hit(Key::Escape) && !Popup::is_any_open(ctx) {
            if self.help {
                self.help = false;
            } else if self.tour.is_some() {
                self.go_tour(None);
            } else if self.inspect.is_some() {
                self.inspect = None;
            } else if self.scene.focus.is_some() {
                self.select(None);
            } else if self.drawer {
                self.drawer = false;
            } else {
                self.filter = Filter::default();
            }
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::F)) {
            ctx.memory_mut(|m| m.request_focus(Id::new("search")));
        }
        if typing {
            return;
        }
        for (i, k) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
            if hit(k) {
                self.scene.view = i;
            }
        }
        if hit(Key::Space) {
            self.toggle_play();
        }
        if hit(Key::L) {
            self.model.go_live();
        }
        if hit(Key::D) {
            self.drawer ^= true;
            self.refresh(true);
        }
        if hit(Key::Slash) {
            ctx.memory_mut(|m| m.request_focus(Id::new("search")));
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_))));
        }
    }

    fn toggle_play(&mut self) {
        let m = &mut self.model;
        if m.playing {
            (m.playing, m.live) = (false, false);
        } else {
            m.playing = true;
            if m.is_file() && m.now() >= m.last() {
                m.seek(m.first());
            }
        }
    }

    pub fn select(&mut self, p: Option<Pick>) {
        self.scene.focus = p;
        self.sel_links.clear();
        self.refresh(true);
    }

    /// Recompute what need not change every frame.
    fn refresh(&mut self, now: bool) {
        self.headline();
        if let Some(p) = &self.scene.focus {
            if let Some(l) = self.scene.links_of(p) {
                self.sel_links = l;
            }
            self.history = self.model.history(&self.sel_links.iter().copied().collect());
        }
        let (m, f) = (&self.model, &self.filter);
        let sel: Option<HashSet<usize>> = self.scene.focus.as_ref().map(|_| self.sel_links.iter().copied().collect());
        let shown: Vec<bool> = m.links.iter().enumerate().map(|(i, l)| m.shows(f, l) && sel.as_ref().is_none_or(|s| s.contains(&i))).collect();
        if !self.drawer {
            return;
        }
        if self.tab == Tab::Connections {
            self.rows = m.flows.iter().filter(|(_, x)| shown[x.link] && x.m.last > f64::NEG_INFINITY).map(|(id, x)| row(m, f, *id, x)).collect();
            self.sort_rows();
        } else if now || !self.hold() {
            let big = self.big_only;
            self.pkts = m.packets(500, |x, p| {
                shown[x.link] && (f.dir == Dir::Both || p.up == (f.dir == Dir::Sent)) && (!big || p.len > 1000)
            });
        }
    }

    /// Keep the packet list still while someone is reading one.
    fn hold(&self) -> bool {
        self.inspect.is_some()
    }

    fn sort_rows(&mut self) {
        let (c, up) = self.sort;
        self.rows.sort_by(|a, b| {
            let o = a.sort[c].total_cmp(&b.sort[c]).then_with(|| if a.sort[c] == 0.0 { a.cells[c].to_lowercase().cmp(&b.cells[c].to_lowercase()) } else { std::cmp::Ordering::Equal });
            if up { o } else { o.reverse() }.then(a.flow.cmp(&b.flow))
        });
    }

    fn headline(&mut self) {
        let (m, f) = (&self.model, &self.filter);
        let t = m.now();
        let (mut sum, mut best, mut kept) = ([0f64; 2], (0.0, None), 0.0);
        for (i, l) in m.links.iter().enumerate().filter(|(_, l)| m.shows(f, l)) {
            let r = f.rate(l.m.rate(t));
            sum = [sum[0] + r[0], sum[1] + r[1]];
            let n = r[0] + r[1];
            if n > best.0 {
                best = (n, Some(i));
            }
            if self.leader == Some(i) {
                kept = n;
            }
        }
        if kept > best.0 * 0.6 {
            best.1 = self.leader; // avoid flip-flopping
        }
        self.leader = best.1;
        let top = match best.1.map(|i| &m.links[i]) {
            Some(l) if best.0 > 1500.0 => {
                let r = f.rate(l.m.rate(t));
                let much = r[0] + r[1] > 30_000.0;
                match (l.place, r[0] > r[1]) {
                    (Place::Unknown, _) => format!("Calls, games or other live traffic: {}", speed(r[0] + r[1])),
                    _ if much && l.cls == 2 => format!("{} is exchanging live data with {}", l.app, l.site),
                    (_, true) if much => format!("{} is sending data to {}", l.app, l.site),
                    (_, false) if much => format!("{} is downloading from {}", l.app, l.site),
                    _ => format!("{} is chatting with {}", l.app, l.site),
                }
            }
            _ if m.links.is_empty() => String::new(),
            _ => "All quiet".into(),
        };
        let mut sub = if m.links.is_empty() { String::new() } else { format!("{} coming in, {} going out", speed(sum[1]), speed(sum[0])) };
        if !m.live && !sub.is_empty() {
            sub += &format!(", at {}", words::clock(t, false));
        }
        self.headline = (top, sub);
    }

    // ---- Top ------------------------------------------------------------------------

    fn top(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // Painted, not laid out: it is taller than the row and must not push it.
            let (r, _) = ui.allocate_exact_size(vec2(42.0, 28.0), Sense::hover());
            self.logo(ui, 46.0).paint_at(ui, Rect::from_center_size(r.center(), vec2(46.0, 46.0)));
            self.source_menu(ui);
            let wide = ui.available_width();
            let right = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Help").clicked() {
                    self.help = true;
                }
                if ui.selectable_label(self.drawer, "Details").on_hover_text("Every connection and packet, as a list (D)").clicked() {
                    self.drawer ^= true;
                    self.refresh(true);
                }
            });
            let _ = (wide, right);
        });
        // The view switch sits in the middle of the window, whatever flanks it.
        let r = ui.min_rect();
        let mid = Rect::from_center_size(pos2(r.center().x, r.top() + 14.0), vec2(290.0, 28.0));
        ui.scope_builder(UiBuilder::new().max_rect(mid).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (i, (name, tip)) in [
                ("Flow", "Which app talks to which place (1)"),
                ("Distance", "How far away each place is (2)"),
                ("Timeline", "When things happen (3)"),
            ].into_iter().enumerate() {
                let b = Button::selectable(self.scene.view == i, name).min_size(vec2(92.0, 28.0));
                if ui.add(b).on_hover_text(tip).clicked() {
                    self.scene.view = i;
                }
            }
        });
    }

    fn logo(&mut self, ui: &egui::Ui, size: f32) -> Image<'static> {
        let t = self.logo.get_or_insert_with(|| {
            let px = image::load_from_memory(include_bytes!("../assets/icon.png")).expect("bundled icon").to_rgba8();
            let img = ColorImage::from_rgba_unmultiplied([px.width() as usize, px.height() as usize], &px);
            let smooth = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
            ui.ctx().load_texture("logo", img, smooth)
        });
        Image::new((t.id(), vec2(size, size))).alt_text("wireSHREK")
    }

    fn source_menu(&mut self, ui: &mut egui::Ui) {
        let s = &self.model.source;
        let name = match s.kind {
            Kind::None => "Starting".into(),
            Kind::Connections => "Live traffic".into(),
            Kind::Packets => "Live traffic, every packet".into(),
            Kind::File => s.name.clone(),
            Kind::Demo => "Demo (made-up traffic)".into(),
        };
        let kind = s.kind;
        let color = if s.error.is_some() { CLASSES[5].color } else if kind == Kind::File { SOFT } else { BAR_IN };
        dot(ui, color);
        MenuButton::new(format!("{name}  ▾")).ui(ui, |ui| ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
            ui.set_width(330.0);
            let item = |ui: &mut egui::Ui, on: bool, title: &str, note: &str| {
                let f = Frame::new().fill(if on { CHOSEN } else { Color32::TRANSPARENT }).corner_radius(9).inner_margin(Margin::symmetric(10, 7));
                let r = f.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(strong(title, 14.0));
                    ui.add(Label::new(soft(note)).wrap());
                });
                let r = ui.interact(r.response.rect, ui.id().with(title), Sense::click());
                r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, title));
                if r.hovered() {
                    ui.painter().rect_stroke(r.rect, 9, Stroke::new(1.0_f32, BAR_OUT), StrokeKind::Inside);
                }
                r.clicked()
            };
            if item(ui, kind == Kind::Connections, "Live traffic", "Which app talks to which place, and how much. Always works.") {
                ui.close();
                let _ = self.connections();
            }
            if self.permitted {
                if item(ui, kind == Kind::Packets, "Live traffic, every packet", "Also shows calls, games, name lookups and what is in each packet.") {
                    ui.close();
                    if let Err(e) = packets::live(self.engine.clone()) {
                        self.permitted = packets::permitted();
                        self.say(e);
                    }
                }
            } else {
                Frame::new().fill(RAISED).corner_radius(9).inner_margin(10).show(ui, |ui| {
                    ui.add(Label::new(soft("To see every single packet, including calls and games, wireSHREK needs your permission to read raw traffic. You type your password once.")).wrap());
                    let t = if self.unlocking { "Waiting for your password" } else { "Turn on packet capture" };
                    if ui.add_enabled(!self.unlocking, action(t)).clicked() {
                        self.unlocking = true;
                        let tx = self.channel.0.clone();
                        std::thread::spawn(move || tx.send(News::Unlocked(packets::unlock())));
                    }
                });
            }
            if item(ui, kind == Kind::File, "Open a recording", "A capture file (.pcap or .pcapng) from here or from Wireshark.") {
                ui.close();
                self.dialog(|| {
                    let f = rfd::FileDialog::new().set_title("Open a recording").add_filter("Capture files", &["pcap", "pcapng", "cap"]);
                    f.pick_file().map(News::Open)
                });
            }
            if kind == Kind::Packets && item(ui, false, "Save a recording", "The packets captured most recently, as a .pcap file.") {
                ui.close();
                let e = self.engine.clone();
                self.dialog(move || {
                    let p = rfd::FileDialog::new().set_title("Save a recording").set_file_name("wireSHREK.pcap").save_file()?;
                    Some(News::Toast(match std::fs::write(&p, packets::export(&e)) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => format!("Could not save: {e}"),
                    }))
                });
            }
            if item(ui, kind == Kind::Demo, "Demo", "Made-up traffic, to try things out.") {
                ui.close();
                demo::run(self.engine.clone());
            }
        }));
    }

    fn filters(&mut self, ui: &mut egui::Ui) {
        let before = self.filter.clone();
        ui.horizontal(|ui| {
            let t = TextEdit::singleline(&mut self.filter.text)
                .id(Id::new("search"))
                .hint_text(RichText::new("Find an app, place or address").color(FAINT))
                .desired_width(220.0)
                .margin(Margin::symmetric(10, 6));
            ui.add(t);
            let (m, f) = (&self.model, &mut self.filter);
            // Offer what is there, given the rest of the filter.
            let list = |skip: &str, get: fn(&crate::model::Link) -> &String| {
                let mut v: BTreeMap<String, u64> = BTreeMap::new();
                for l in m.links.iter().filter(|l| m.shows_but(f, l, skip) && l.m.bytes() > 0) {
                    *v.entry(get(l).clone()).or_default() += l.m.bytes();
                }
                let mut v: Vec<_> = v.into_iter().collect();
                v.sort_by(|a, b| b.1.cmp(&a.1));
                v
            };
            let (apps, sites) = (list("apps", |l| &l.app), list("sites", |l| &l.site));
            tick_menu(ui, "App", &mut f.apps, &apps);
            tick_menu(ui, "Place", &mut f.sites, &sites);

            let off = m.ifaces.iter().filter(|i| f.no_via.contains(&i.label) && i.label != "Inside this computer").count();
            menu(ui, if off > 0 { format!("Network: {} hidden", off) } else { "Network".into() }, off > 0, |ui| {
                ui.label(soft("Show traffic going through"));
                for i in &m.ifaces {
                    let mut on = !f.no_via.contains(&i.label);
                    let name = if i.label.contains(&i.dev) || i.dev == "file" { i.label.clone() } else { format!("{}  ({})", i.label, i.dev) };
                    if tick(ui, &mut on, name).on_hover_text(i.about()).changed() {
                        if on { f.no_via.remove(&i.label); } else { f.no_via.insert(i.label.clone()); }
                    }
                }
            });
            let n = f.classes.iter().filter(|c| **c).count();
            let title = match n {
                6 => "Kind".into(),
                1 => format!("Kind: {}", CLASSES[f.classes.iter().position(|c| *c).unwrap()].name),
                n => format!("Kind: {n} of 6"),
            };
            menu(ui, title, n < 6, |ui| {
                for (i, c) in CLASSES.iter().enumerate() {
                    ui.horizontal(|ui| {
                        tick(ui, &mut f.classes[i], "").on_hover_text(c.plain);
                        dot(ui, c.color);
                        if ui.add(Label::new(c.name).sense(Sense::click())).on_hover_text(c.plain).clicked() {
                            f.classes[i] ^= true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("only").clicked() {
                                f.classes = [false; 6];
                                f.classes[i] = true;
                            }
                        });
                    });
                }
                if ui.button("Show all").clicked() {
                    f.classes = [true; 6];
                }
            });
            let title = match f.places.len() {
                0 => "Where".into(),
                1 => words::place(*f.places.first().unwrap()).into(),
                n => format!("Where: {n}"),
            };
            menu(ui, title, !f.places.is_empty(), |ui| {
                for p in [Place::Internet, Place::Nearby, Place::Everyone, Place::ThisComputer, Place::Unknown] {
                    let mut on = f.places.contains(&p);
                    if tick(ui, &mut on, words::place(p)).changed() {
                        if on { f.places.insert(p); } else { f.places.remove(&p); }
                        if p == Place::ThisComputer && on {
                            f.no_via.remove("Inside this computer");
                        }
                    }
                }
            });
            let title = match f.dir {
                Dir::Both => "Direction",
                Dir::Received => "Only received",
                Dir::Sent => "Only sent",
            };
            menu(ui, title.into(), f.dir != Dir::Both, |ui| {
                for (d, s) in [(Dir::Both, "Sent and received"), (Dir::Received, "Only received"), (Dir::Sent, "Only sent")] {
                    ui.radio_value(&mut f.dir, d, s);
                }
            });
            if *f != Filter::default() && ui.button("Clear filters").clicked() {
                *f = Filter::default();
            }
        });
        if self.filter != before {
            self.scene.recast();
            self.scene.drop_particles();
            self.refresh(true);
        }
    }

    // ---- The picture ------------------------------------------------------------------

    fn picture(&mut self, ui: &mut egui::Ui, dt: f32, pace: f32, real: Duration) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.stage = rect;
        let size = [rect.width(), rect.height()];
        self.scene.update(&mut self.model, &self.filter, size, dt, pace);

        if let Some(r) = &self.renderer {
            let pic = self.scene.picture(&self.model, &self.filter);
            let r = r.clone();
            r.lock().unwrap().adapt(real.as_secs_f32() * 1000.0);
            let cb = egui_glow::CallbackFn::new(move |info, p| r.lock().unwrap().draw(p, &info, &pic));
            ui.painter().add(PaintCallback { rect, callback: Arc::new(cb) });
        }
        let p = ui.painter_at(rect);
        self.scene.labels(&p, rect.min);

        let (c, top) = (rect.center().x, rect.top());
        p.text(pos2(c, top + 22.0), Align2::CENTER_CENTER, &self.headline.0, FontId::new(20.0, FontFamily::Name("bold".into())), INK);
        p.text(pos2(c, top + 46.0), Align2::CENTER_CENTER, &self.headline.1, FontId::proportional(13.5), SOFT);

        if self.scene.nodes.is_empty() && self.started.elapsed() > Duration::from_millis(2500) {
            let (a, b) = if self.filter != Filter::default() {
                ("Nothing matches", "Try clearing a filter.")
            } else if self.model.source.loading {
                ("Opening the recording", "")
            } else if self.model.is_file() && !self.model.log.is_empty() {
                ("Quiet at this moment", "Drag the timeline below to another time.")
            } else if self.model.has_loopback_only() {
                ("No network connection", "Connect to Wi-Fi or plug in a cable.")
            } else {
                ("Listening", "Nothing is moving yet. Open a website and watch it appear.")
            };
            p.text(rect.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, a, FontId::new(24.0, FontFamily::Name("bold".into())), INK);
            p.text(rect.center() + vec2(0.0, 18.0), Align2::CENTER_CENTER, b, FontId::proportional(15.0), SOFT);
        }
        if let Some((s, _)) = self.news.as_ref().filter(|n| n.1.elapsed() < Duration::from_secs(6) && self.tour.is_none()) {
            p.text(rect.left_bottom() + vec2(16.0, -12.0), Align2::LEFT_CENTER, s, FontId::proportional(13.0), SOFT);
        }

        // Pointer.
        let at = resp.hover_pos().map(|q| q - rect.min.to_vec2());
        if self.scene.view == 1 {
            if resp.dragged() {
                self.scene.dragging = true;
                let d = resp.drag_delta();
                self.scene.yaw -= d.x * 0.006;
                self.scene.pitch = (self.scene.pitch + d.y * 0.005).clamp(0.08, 1.5);
            }
            if resp.hovered() {
                let z = ui.input(|i| i.smooth_scroll_delta.y * 0.002 + i.zoom_delta().ln());
                self.scene.zoom = (self.scene.zoom * z.exp()).clamp(0.5, 2.6);
            }
        }
        if !resp.dragged() {
            self.scene.dragging = false;
            self.scene.hover = at.and_then(|q| self.scene.pick(q));
        }
        if let Some(h) = self.scene.hover.clone() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let text = self.hint(&h);
            resp.clone().on_hover_ui_at_pointer(|ui| {
                ui.add(Label::new(strong(text.0, 14.0)).extend());
                for l in text.1 {
                    ui.add(Label::new(soft(l)).extend());
                }
            });
        }
        if resp.clicked() {
            let hit = at.and_then(|q| self.scene.pick(q));
            self.select(hit);
        }
    }

    fn hint(&self, p: &Pick) -> (String, Vec<String>) {
        let (title, up, down) = match p {
            Pick::Node(c, n) => {
                let x = self.scene.node(*c, n);
                (n.clone(), x.map_or(0.0, |x| x.up), x.map_or(0.0, |x| x.down))
            }
            Pick::Wire(a, g, h, c) => {
                let w = self.scene.links_of(p).and_then(|l| self.model.links[l[0]].wire).map(|w| self.scene.wires[w].bps);
                let w = w.unwrap_or_default();
                return (format!("{a} and {h}"), vec![
                    format!("{}, through {g}", CLASSES[*c as usize].name),
                    format!("{} received, {} sent", speed(w[1] as f64), speed(w[0] as f64)),
                    "Click to learn more".into(),
                ]);
            }
        };
        let mut v = vec![format!("{} received, {} sent", speed(down as f64), speed(up as f64))];
        if let Some(n) = self.scene.node(Col::Site, &title).filter(|n| n.rtt > 0.0 && matches!(p, Pick::Node(Col::Site, _))) {
            v.push(format!("{}: {} there and back", words::distance(n.rtt), millis(n.rtt)));
        }
        v.push("Click to learn more".into());
        (title, v)
    }

    // ---- Explanation panel ----------------------------------------------------------------

    fn side(&mut self, ui: &mut egui::Ui) {
        let Some(p) = self.scene.focus.clone() else { return };
        let mut go: Option<Option<Pick>> = None;
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if ui.button("Close").clicked() {
                go = Some(None);
            }
            ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                let (kind, title) = match &p {
                    Pick::Node(Col::App, n) => ("App", n.clone()),
                    Pick::Node(Col::Gate, n) => ("Network connection", n.clone()),
                    Pick::Node(Col::Site, n) => ("Place", n.clone()),
                    Pick::Wire(a, _, h, _) => ("Conversation", format!("{a} and {h}")),
                };
                ui.label(soft(kind));
                ui.add(Label::new(strong(title, 19.0)).wrap());
            });
        });
        let m = &self.model;
        let t = m.now();
        let links: Vec<usize> = self.sel_links.iter().copied().filter(|&l| m.links[l].moved.is_none() && !m.links[l].flows.is_empty()).collect();
        if links.is_empty() {
            ui.add_space(8.0);
            ui.label(soft("This has gone quiet. Rewind the timeline to see it again."));
        } else {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(4.0);
                let mut flows: Vec<&Flow> = links.iter().flat_map(|&l| m.links[l].flows.iter()).filter_map(|f| m.flows.get(f)).collect();
                flows.sort_by_key(|f| std::cmp::Reverse(f.m.bytes()));
                let first = &flows[0].info;
                let para = |ui: &mut egui::Ui, s: String| ui.add(Label::new(RichText::new(s).color(INK)).wrap());
                match &p {
                    Pick::Node(Col::App, n) => {
                        let sites: BTreeSet<&str> = links.iter().map(|&l| m.links[l].site.as_str()).collect();
                        let say = match n.as_str() {
                            "System" => "Background work by your computer itself.".to_string(),
                            "System service" => "A background program that belongs to the system.".into(),
                            "Unknown app" => "A program that finished, or that belongs to another user, before it could be identified.".into(),
                            _ => "A program on this computer.".into(),
                        };
                        para(ui, format!("{say} It is talking to {}.", if sites.len() == 1 { sites.first().unwrap().to_string() } else { format!("{} places", sites.len()) }));
                    }
                    Pick::Node(Col::Gate, n) => {
                        let about = m.ifaces.iter().find(|i| i.label == *n);
                        para(ui, about.map_or("", |i| i.about()).into());
                        if let Some(i) = about.filter(|i| i.dev != "file") {
                            ui.label(soft(format!("Your system calls it {}.", i.dev)));
                        }
                    }
                    Pick::Node(Col::Site, _) if links.iter().all(|&l| m.links[l].place == m.links[links[0]].place) => {
                        para(ui, format!("{}. {}", words::place(first.place), words::about(first)));
                    }
                    _ => {
                        para(ui, words::about(first));
                    }
                }
                if links.iter().any(|&l| m.links[l].cls == NOT_LOCKED) && !matches!(p, Pick::Wire(..)) {
                    Frame::new().fill(Color32::from_rgb(0x2c, 0x1a, 0x13)).corner_radius(8).inner_margin(10).show(ui, |ui| {
                        let all = links.iter().all(|&l| m.links[l].cls == NOT_LOCKED);
                        let what = if all { "This is not locked." } else { "Some of this is not locked." };
                        ui.add(Label::new(format!("{what} Anyone along the way could read it, so avoid typing passwords there.")).wrap());
                    });
                }
                let (mut r, mut n) = ([0f64; 2], [0u64; 2]);
                for &l in &links {
                    let q = m.links[l].m.rate(t);
                    r = [r[0] + q[0], r[1] + q[1]];
                    n = [n[0] + m.links[l].m.n[0], n[1] + m.links[l].m.n[2]];
                }
                ui.add_space(6.0);
                ui.columns(2, |c| {
                    for (c, (i, word)) in c.iter_mut().zip([(1, "received"), (0, "sent")]) {
                        c.label(strong(speed(r[i]), 19.0));
                        c.label(soft(format!("{word}, {} so far", bytes(n[i] as f64))));
                    }
                });
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
                mirrored(ui.painter(), rect, &self.history);
                ui.label(soft("Last minute. Received above the line, sent below."));

                let others = |ui: &mut egui::Ui, title: &str, col: Col, go: &mut Option<Option<Pick>>| {
                    let mut v: BTreeMap<&str, (u64, u8)> = BTreeMap::new();
                    for &l in &links {
                        let l = &m.links[l];
                        let e = v.entry(if col == Col::App { &l.app } else { &l.site }).or_insert((0, l.cls));
                        e.0 += l.m.bytes();
                    }
                    let mut v: Vec<_> = v.into_iter().collect();
                    v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
                    ui.add_space(8.0);
                    ui.label(strong(title, 13.5));
                    for (name, (n, cls)) in v.iter().take(8) {
                        ui.horizontal(|ui| {
                            dot(ui, CLASSES[*cls as usize].color);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(soft(bytes(*n as f64)));
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    let b = Button::new(*name).frame(false).truncate();
                                    if ui.add(b).clicked() {
                                        *go = Some(Some(Pick::Node(col, name.to_string())));
                                    }
                                });
                            });
                        });
                    }
                    if v.len() > 8 {
                        ui.label(soft(format!("and {} more, listed in Details", v.len() - 8)));
                    }
                };
                if !matches!(p, Pick::Node(Col::App, _) | Pick::Wire(..)) {
                    others(ui, "Used by", Col::App, &mut go);
                }
                if matches!(p, Pick::Node(Col::App | Col::Gate, _)) {
                    others(ui, "Talks to", Col::Site, &mut go);
                }
                if matches!(p, Pick::Node(Col::Site, _) | Pick::Wire(..)) && first.place != Place::Unknown {
                    ui.add_space(8.0);
                    ui.label(strong("Technical", 13.5));
                    let mut seen = BTreeSet::new();
                    for f in flows.iter().filter(|f| seen.insert(f.info.ip)).take(5) {
                        let i = &f.info;
                        let host = if i.host == i.ip.to_string() { String::new() } else { format!("{}\n", i.host) };
                        ui.add(Label::new(soft(format!("{host}{}  {}", i.ip, millis(i.rtt)))).wrap().selectable(true));
                    }
                }
                ui.add_space(10.0);
                if ui.add(action("List these connections")).clicked() {
                    (self.drawer, self.tab) = (true, Tab::Connections);
                    go = Some(Some(p.clone()));
                }
            });
        }
        if let Some(g) = go {
            self.select(g);
        }
    }

    // ---- Details ---------------------------------------------------------------------------

    fn details(&mut self, ui: &mut egui::Ui) {
        let mut again = false;
        ui.horizontal(|ui| {
            for (t, s) in [(Tab::Connections, "Connections"), (Tab::Packets, "Packets")] {
                if ui.add(Button::selectable(self.tab == t, s)).clicked() {
                    (self.tab, self.inspect, again) = (t, None, true);
                }
            }
            if tick(ui, &mut self.technical, "Technical view").on_hover_text("Adds addresses, ports and protocol names").changed() {
                self.save();
            }
            if self.tab == Tab::Packets && tick(ui, &mut self.big_only, "Big packets only").on_hover_text("More than 1,000 bytes").changed() {
                again = true;
            }
            let part = self.scene.focus.is_some() || self.filter != Filter::default();
            let mut note = match self.tab {
                Tab::Connections => format!("{} connections", self.rows.len()),
                Tab::Packets if self.pkts.is_empty() => String::new(),
                Tab::Packets if self.hold() => "List paused while you read".into(),
                Tab::Packets => if part { "Newest first, matching what you picked. Click one to open it." } else { "Newest first. Click one to open it." }.into(),
            };
            if part && self.tab == Tab::Connections {
                note += ", matching what you picked";
            }
            if self.tab == Tab::Packets && self.model.source.dropped > 0 {
                note += &format!(". {} were missed because traffic was too fast", self.model.source.dropped);
            }
            ui.label(soft(note));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Close list").clicked() {
                    self.drawer = false;
                }
            });
        });
        if again {
            self.refresh(true);
        }
        match self.tab {
            Tab::Connections => self.connections_table(ui),
            Tab::Packets => self.packets_table(ui),
        }
    }

    fn connections_table(&mut self, ui: &mut egui::Ui) {
        if self.rows.is_empty() {
            ui.centered_and_justified(|ui| ui.label(soft("No connections here yet.")));
            return;
        }
        // (cell, title, width, technical only)
        let cols: Vec<(usize, &str, f32)> = [
            (0, "App", 150.0, false), (1, "Place", 210.0, false), (2, "Through", 120.0, false), (3, "What it is", 220.0, false),
            (4, "Address", 230.0, true), (5, "Protocol", 80.0, true), (6, "Round trip", 90.0, true),
            (7, "Received", 85.0, false), (8, "Sent", 80.0, false), (9, "Total", 80.0, false),
        ].into_iter().filter(|c| self.technical || !c.3).map(|c| (c.0, c.1, c.2)).collect();
        let (mut sort, mut pick) = (self.sort, None);
        ScrollArea::horizontal().show(ui, |ui| {
            let mut t = TableBuilder::new(ui).striped(true).sense(Sense::click()).cell_layout(Layout::left_to_right(Align::Center));
            for (i, c) in cols.iter().enumerate() {
                t = t.column(if i + 1 == cols.len() { Column::remainder().at_least(c.2) } else { Column::initial(c.2).at_least(60.0).resizable(true).clip(true) });
            }
            t.header(26.0, |mut h| {
                for &(c, name, _) in &cols {
                    h.col(|ui| {
                        let arrow = if sort.0 == c { if sort.1 { "  ↑" } else { "  ↓" } } else { "" };
                        if ui.add(Button::new(soft(format!("{name}{arrow}"))).frame(false)).clicked() {
                            sort = (c, if sort.0 == c { !sort.1 } else { c < 6 });
                        }
                    });
                }
            })
            .body(|b| {
                b.rows(25.0, self.rows.len(), |mut r| {
                    let x = &self.rows[r.index()];
                    for &(c, ..) in &cols {
                        r.col(|ui| {
                            if c == 0 {
                                dot(ui, CLASSES[x.cls as usize].color);
                            }
                            ui.add(Label::new(RichText::new(&x.cells[c]).size(13.0)).truncate());
                        });
                    }
                    if r.response().on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        pick = Some(x.link);
                    }
                });
            });
        });
        if sort != self.sort {
            self.sort = sort;
            self.sort_rows();
        }
        if let Some(l) = pick {
            let l = &self.model.links[self.model.current(l)];
            let p = Pick::Wire(l.app.clone(), self.model.via(l.via).into(), l.site.clone(), l.cls);
            if self.scene.links_of(&p).is_some() {
                self.select(Some(p));
            } else {
                let p = Pick::Node(Col::Site, l.site.clone());
                if self.scene.links_of(&p).is_some() {
                    self.select(Some(p));
                } else {
                    self.say("That connection is not on the picture right now. Rewind the timeline to see it.");
                }
            }
        }
    }

    fn packets_table(&mut self, ui: &mut egui::Ui) {
        if !matches!(self.model.source.kind, Kind::Packets | Kind::File) {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                ui.label(strong("Packets are the single parcels of data", 15.0));
                ui.label(soft("To see them one by one, turn on packet capture or open a recording, from the menu at the top left."));
            });
            return;
        }
        if self.pkts.is_empty() {
            ui.centered_and_justified(|ui| ui.label(soft("No packets here yet.")));
            return;
        }
        if self.inspect.is_some() {
            SidePanel::right("inspect").frame(Frame::new().inner_margin(Margin { left: 14, ..Margin::ZERO })).default_width(520.0).width_range(320.0..=760.0).show_inside(ui, |ui| self.inspector(ui));
        }
        let (tech, mut open) = (self.technical, None);
        let t = TableBuilder::new(ui).id_salt("packets").striped(true).sense(Sense::click()).cell_layout(Layout::left_to_right(Align::Center));
        let t = t.column(Column::exact(95.0)).column(Column::initial(250.0).resizable(true).clip(true));
        let t = if tech { t.column(Column::initial(250.0).resizable(true).clip(true)).column(Column::exact(70.0)) } else { t };
        t.column(Column::exact(65.0)).column(Column::remainder().clip(true))
            .header(26.0, |mut h| {
                let names: &[&str] = if tech { &["Time", "Who to whom", "Addresses", "Protocol", "Size", "What happened"] } else { &["Time", "Who to whom", "Size", "What happened"] };
                for n in names {
                    h.col(|ui| {
                        ui.label(soft(*n));
                    });
                }
            })
            .body(|b| {
                b.rows(25.0, self.pkts.len(), |mut r| {
                    let p = &self.pkts[r.index()];
                    let Some(f) = self.model.flows.get(&p.flow).map(|f| &f.info) else { return };
                    r.set_selected(self.inspect.as_ref().is_some_and(|i| i.pkt.id == p.id));
                    let cell = |ui: &mut egui::Ui, s: String| ui.add(Label::new(RichText::new(s).size(13.0)).truncate());
                    r.col(|ui| {
                        cell(ui, words::clock(p.ts, true));
                    });
                    r.col(|ui| {
                        dot(ui, CLASSES[f.cls as usize].color);
                        cell(ui, if p.up { format!("{} → {}", f.app, f.site) } else { format!("{} → {}", f.site, f.app) });
                    });
                    if tech {
                        r.col(|ui| {
                            let (l, q) = (addr(&f.l, f.lp), addr(&f.ip, f.rp));
                            cell(ui, if p.up { format!("{l} → {q}") } else { format!("{q} → {l}") });
                        });
                        r.col(|ui| {
                            cell(ui, f.svc.into());
                        });
                    }
                    r.col(|ui| {
                        cell(ui, bytes(p.len as f64));
                    });
                    r.col(|ui| {
                        cell(ui, p.info.clone());
                    });
                    if r.response().on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        open = Some(p.clone());
                    }
                });
            });
        if let Some(pkt) = open {
            let e = self.engine.lock();
            match e.raw(pkt.id) {
                Some(r) => {
                    let data = r.data.to_vec();
                    self.inspect = Some(Inspect { layers: parse::layers(r.linktype, &data), data, pkt });
                }
                None => {
                    drop(e);
                    self.say("That packet is too old and has been forgotten.");
                }
            }
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        let Some(i) = &self.inspect else { return };
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(strong("Inside this packet", 15.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = ui.button("Close packet").clicked());
        });
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add(Label::new(&i.pkt.info).wrap().selectable(true));
            ui.label(soft("A packet is wrapped in layers, like a letter in envelopes. Point at one to light up its bytes."));
            let mut lit = None;
            for l in &i.layers {
                let r = Frame::new().fill(CARD).corner_radius(9).inner_margin(Margin::symmetric(11, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(strong(l.title, 14.0));
                    ui.add(Label::new(soft(l.plain)).wrap());
                    if self.technical || l.title.starts_with("IP") || l.fields.first().is_some_and(|f| f.0 == "Summary") {
                        Grid::new(l.title).num_columns(2).spacing([14.0, 3.0]).show(ui, |ui| {
                            for (k, v) in &l.fields {
                                ui.label(soft(*k));
                                ui.add(Label::new(RichText::new(v).size(13.0)).wrap().selectable(true));
                                ui.end_row();
                            }
                        });
                    }
                });
                let r = ui.interact(r.response.rect, ui.id().with(("layer", l.title)), Sense::hover());
                if r.contains_pointer() {
                    ui.painter().rect_stroke(r.rect, 9, Stroke::new(1.0_f32, BAR_IN), StrokeKind::Inside);
                    lit = Some((l.from, l.to));
                }
            }
            ui.add_space(4.0);
            ui.label(soft("The raw bytes"));
            let shown = i.data.len().min(2048);
            let mut job = text::LayoutJob::default();
            let fmt = |c, bg| TextFormat { font_id: FontId::monospace(12.0), color: c, background: bg, ..Default::default() };
            for (n, row) in i.data[..shown].chunks(16).enumerate() {
                job.append(&format!("{:04x}  ", n * 16), 0.0, fmt(FAINT, Color32::TRANSPARENT));
                for (k, b) in row.iter().enumerate() {
                    let on = lit.is_some_and(|(a, z)| (a..z).contains(&(n * 16 + k)));
                    job.append(&format!("{b:02x} "), 0.0, if on { fmt(INK, CHOSEN) } else { fmt(SOFT, Color32::TRANSPARENT) });
                }
                let text: String = row.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
                job.append(&format!("{} {text}\n", "   ".repeat(16 - row.len())), 0.0, fmt(FAINT, Color32::TRANSPARENT));
            }
            ui.add(Label::new(job).extend());
            if i.data.len() > shown {
                ui.label(soft(format!("First {} of {}", bytes(shown as f64), bytes(i.data.len() as f64))));
            }
        });
        if close {
            self.inspect = None;
        }
    }

    // ---- Bottom -----------------------------------------------------------------------------

    fn legend(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let wide: f32 = CLASSES.iter().map(|c| ui.painter().layout_no_wrap(c.name.into(), FontId::proportional(13.0), INK).size().x + 34.0).sum();
            ui.add_space(((ui.available_width() - wide) / 2.0).max(0.0));
            for (i, c) in CLASSES.iter().enumerate() {
                dot(ui, c.color);
                let on = self.filter.classes[i];
                let mut t = soft(c.name);
                if !on {
                    t = t.strikethrough().color(FAINT);
                }
                if ui.add(Label::new(t).sense(Sense::click())).on_hover_text(format!("{}\nClick to hide or show.", c.plain)).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.filter.classes[i] = !on;
                    self.scene.recast();
                    self.refresh(true);
                }
                ui.add_space(8.0);
            }
        });
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let playing = self.model.playing;
            let b = ui.add(Button::new(if playing { "Pause" } else { "Play" }).min_size(vec2(62.0, 34.0)));
            if b.on_hover_text("Space").clicked() {
                self.toggle_play();
            }
            let m = &mut self.model;
            let title = match m.speed {
                s if s < 1.0 => "Slow motion".into(),
                s => format!("{s:.0}× speed"),
            };
            menu(ui, title, m.speed != 1.0, |ui| {
                for (s, n) in [(0.25, "Slow motion"), (1.0, "Normal speed"), (4.0, "4× speed"), (16.0, "16× speed")] {
                    if ui.radio(m.speed == s, n).clicked() {
                        (m.speed, m.playing) = (s, true);
                        if s < 1.0 {
                            m.live = false; // slow motion necessarily falls behind
                        }
                    }
                }
            });
            let button = if m.is_file() { 0.0 } else { 112.0 };
            let (rect, r) = ui.allocate_exact_size(vec2((ui.available_width() - button).max(80.0), 48.0), Sense::click_and_drag());
            r.widget_info(|| WidgetInfo::labeled(WidgetType::Slider, true, "Timeline"));
            self.timeline(ui, rect, r);
            if !self.model.is_file() {
                let live = self.model.live;
                let b = if live { Button::new(RichText::new("Live").color(BAR_IN)) } else { action("Back to live") };
                if ui.add(b.min_size(vec2(102.0, 34.0))).clicked() {
                    self.model.go_live();
                    self.scene.drop_particles();
                }
            }
        });
    }

    fn timeline(&mut self, ui: &mut egui::Ui, rect: Rect, r: Response) {
        let m = &mut self.model;
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 10, Color32::from_rgb(0x0b, 0x1a, 0x15));
        if m.log.is_empty() {
            return;
        }
        let (from, to) = if m.is_file() { (m.source.from, m.source.to.max(m.source.from + 1000.0)) } else { (m.first().max(m.last() - 300_000.0), m.last()) };
        // While history is short, keep bars a steady width instead of stretching.
        let full = if m.is_file() { to - from } else { (to - from).max(60_000.0) };
        let x = |t: f64| rect.right() - ((to - t) / full) as f32 * rect.width();
        let time = |x: f32| (to - ((rect.right() - x) / rect.width()) as f64 * full).clamp(from, to);

        if r.is_pointer_button_down_on() {
            self.scrubbing = true;
            m.live = false;
            if let Some(q) = r.interact_pointer_pos() {
                let t = time(q.x);
                if (t - m.now()).abs() > 1.0 {
                    m.seek(t);
                    self.scene.drop_particles();
                }
            }
        } else {
            self.scrubbing = false;
        }

        let mid = rect.center().y;
        let mut cols: BTreeMap<i32, [u64; 2]> = BTreeMap::new();
        for (b, v) in m.bins.range((from / m.bin_ms) as i64 - 1..) {
            let c = cols.entry((x(*b as f64 * m.bin_ms) / 3.0) as i32).or_default();
            *c = [c[0] + v[0], c[1] + v[1]];
        }
        let max = cols.values().flatten().copied().max().unwrap_or(1).max(1) as f32;
        let len = |v: u64| if v == 0 { 0.0 } else { ((v as f32 / max).sqrt() * (rect.height() / 2.0 - 5.0)).max(1.0) };
        let wide = ((m.bin_ms / full) as f32 * rect.width() - 1.0).max(2.0);
        let ph = x(m.now());
        for (c, v) in cols {
            let x = c as f32 * 3.0;
            let k = if x <= ph { 1.0 } else { 0.35 };
            p.rect_filled(Rect::from_min_max(pos2(x, mid - 1.0 - len(v[1])), pos2(x + wide, mid - 1.0)), 0, BAR_IN.gamma_multiply(k));
            p.rect_filled(Rect::from_min_max(pos2(x, mid + 1.0), pos2(x + wide, mid + 1.0 + len(v[0]))), 0, BAR_OUT.gamma_multiply(k));
        }
        for (s, y, a) in [("received", rect.top() + 3.0, Align2::LEFT_TOP), ("sent", rect.bottom() - 3.0, Align2::LEFT_BOTTOM)] {
            p.text(pos2(rect.left() + 9.0, y), a, s, FontId::proportional(11.0), FAINT);
        }
        if !m.live {
            p.vline(ph.clamp(rect.left() + 1.0, rect.right() - 1.0), rect.y_range(), Stroke::new(2.0_f32, INK));
        }
        if let Some(q) = r.hover_pos() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            let s = words::clock(time(q.x), false);
            r.on_hover_ui_at_pointer(|ui| {
                ui.label(s);
                ui.label(soft("Drag to go back in time"));
            });
        }
    }

    // ---- On top ---------------------------------------------------------------------------------

    fn overlays(&mut self, ctx: &Context) {
        if let Some((s, at)) = self.toast.clone() {
            let mut gone = at.elapsed() > Duration::from_secs(12);
            Area::new("toast".into()).order(Order::Foreground).anchor(Align2::CENTER_TOP, [0.0, 150.0]).show(ctx, |ui| {
                Frame::new().fill(RAISED).stroke(Stroke::new(1.0_f32, BAR_OUT)).corner_radius(12).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.add(Label::new(&s).wrap().selectable(true));
                    gone |= ui.button("Dismiss").clicked();
                });
            });
            if gone {
                self.toast = None;
            }
        }
        if let Some(step) = self.tour {
            let (title, body, _) = TOUR[step];
            let mut next = None;
            // Sit under the part being explained.
            let cols = self.scene.columns();
            let x = self.stage.left() + match step { 0 => cols[0], 1 => cols[1], 2 => cols[2], _ => self.stage.width() / 2.0 };
            let x = x.clamp(self.stage.left() + 200.0, (self.stage.right() - 200.0).max(self.stage.left() + 200.0));
            Area::new("tour".into()).order(Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(pos2(x, self.stage.bottom() - 14.0)).show(ctx, |ui| {
                Frame::new().fill(CARD).stroke(Stroke::new(1.0_f32, BAR_OUT)).corner_radius(14).inner_margin(18).show(ui, |ui| {
                    ui.set_width(340.0);
                    ui.label(soft(format!("{} of {}", step + 1, TOUR.len())));
                    ui.label(strong(title, 18.0));
                    ui.add(Label::new(body).wrap());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let last = step + 1 == TOUR.len();
                        if ui.add(action(if last { "Start exploring" } else { "Next" })).clicked() {
                            next = Some(step + 1);
                        }
                        if !last && ui.button("Skip").clicked() {
                            next = Some(TOUR.len());
                        }
                    });
                });
            });
            if next.is_some() {
                self.go_tour(next);
            }
        }
        if self.help {
            let r = Modal::new("help".into()).show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    let logo = self.logo(ui, 64.0);
                    ui.add(logo);
                    ui.label(strong("How to read this", 20.0));
                });
                let mut line = |a: &str, b: &str| {
                    ui.add_space(2.0);
                    ui.label(strong(a, 14.0));
                    ui.add(Label::new(soft(b)).wrap());
                };
                line("Flow", "Your apps, the network they go out through, and the places they reach. Sparks moving right are sent, moving left are received. Wider lines carry more. The scale is compressed, so twice as wide is far more than twice as much.");
                line("Distance", "Places sit further out the longer a message takes to get there and back. Drag to turn, scroll to zoom.");
                line("Timeline", "One row per place over the last 30 seconds. Regular ticks are something checking in by itself.");
                line("Go back in time", "Drag along the bars at the bottom. Live traffic goes back ten minutes.");
                line("Keys", "1, 2, 3 change the view. Space pauses. L returns to live. D opens details. / finds. Esc goes back.");
                line("Privacy", "Nothing leaves this computer, except asking your own DNS server for the names of addresses.");
                ui.add_space(8.0);
                ui.horizontal(|ui| (ui.add(action("Got it")).clicked(), ui.button("Show the tour again").clicked())).inner
            });
            let (done, tour) = r.inner;
            if done || tour || r.should_close() {
                self.help = false;
            }
            if tour {
                self.go_tour(Some(0));
            }
        }
    }
}

fn menu(ui: &mut egui::Ui, title: String, on: bool, f: impl FnOnce(&mut egui::Ui)) {
    let t = RichText::new(format!("{title}  ▾"));
    let b = Button::new(t).fill(if on { CHOSEN } else { RAISED });
    MenuButton::from_button(b)
        .config(MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside))
        .ui(ui, |ui| {
            ui.set_min_width(210.0);
            ScrollArea::vertical().max_height(380.0).show(ui, |ui| ui.with_layout(Layout::top_down(Align::LEFT), f));
        });
}

fn tick_menu(ui: &mut egui::Ui, title: &str, set: &mut BTreeSet<String>, list: &[(String, u64)]) {
    let name = match set.len() {
        0 => title.to_string(),
        1 => format!("{title}: {}", set.first().unwrap()),
        n => format!("{title}: {n} chosen"),
    };
    menu(ui, name, !set.is_empty(), |ui| {
        ui.label(soft("Show only"));
        for (n, b) in list {
            let mut on = set.contains(n);
            ui.horizontal(|ui| {
                if tick(ui, &mut on, n).changed() {
                    if on { set.insert(n.clone()); } else { set.remove(n); }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(soft(bytes(*b as f64))));
            });
        }
        if list.is_empty() {
            ui.label(soft("Nothing yet"));
        }
    });
}

fn addr(ip: &std::net::IpAddr, port: u16) -> String {
    match (ip, port) {
        (ip, 0) => ip.to_string(),
        (std::net::IpAddr::V6(ip), p) => format!("[{ip}]:{p}"),
        (ip, p) => format!("{ip}:{p}"),
    }
}

fn row(m: &Model, f: &Filter, id: u32, x: &Flow) -> Row {
    let i = &x.info;
    let n = f.mask(&x.m.n);
    let known = i.place != Place::Unknown;
    Row {
        flow: id,
        link: x.link,
        cls: i.cls,
        cells: [
            i.app.clone(),
            if known && i.place == Place::Internet && i.host.ends_with(&i.site) { i.host.clone() } else { i.site.clone() },
            m.via(i.via).into(),
            words::service(i.svc).into(),
            if known { addr(&i.ip, i.rp) } else { String::new() },
            i.svc.into(),
            millis(i.rtt),
            bytes(n[2] as f64),
            bytes(n[0] as f64),
            bytes((n[0] + n[2]) as f64),
        ],
        sort: [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, i.rtt as f64, n[2] as f64, n[0] as f64, (n[0] + n[2]) as f64],
    }
}

/// Received above a centre line, sent below, on one shared scale.
fn mirrored(p: &Painter, r: Rect, data: &[[f32; 2]]) {
    let max = data.iter().flatten().copied().fold(1.0, f32::max);
    let step = r.width() / data.len().max(1) as f32;
    let len = |v: f32| if v == 0.0 { 0.0 } else { ((v / max).sqrt() * (r.height() / 2.0 - 3.0)).max(1.0) };
    let mid = r.center().y;
    for (i, v) in data.iter().enumerate() {
        let x = r.left() + i as f32 * step;
        let w = (step - 1.0).max(1.0);
        p.rect_filled(Rect::from_min_max(pos2(x, mid - 1.0 - len(v[1])), pos2(x + w, mid - 1.0)), 0, BAR_IN);
        p.rect_filled(Rect::from_min_max(pos2(x, mid + 1.0), pos2(x + w, mid + 1.0 + len(v[0]))), 0, BAR_OUT);
    }
    p.hline(r.x_range(), mid, Stroke::new(1.0_f32, LINE));
}
