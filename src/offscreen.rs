//! Drives the real interface without a window: clicks and types like a person,
//! checks what happens, and saves pictures. Built with `--features offscreen`:
//!
//!     wireSHREK --offscreen OUT_DIR SCENARIO [FILE.pcap]

use crate::engine::{Engine, Kind};
use crate::model::Dir;
use crate::scene::{Col, Pick};
use crate::ui::{self, Start, Ui};
use eframe::egui::{self, accesskit, *};
use eframe::{egui_glow, glow};
use glow::HasContext as _;
use glutin::api::egl::{device::Device, display::Display};
use glutin::config::{ConfigSurfaceTypes, ConfigTemplateBuilder};
use glutin::context::ContextAttributesBuilder;
use glutin::prelude::*;
use glutin::surface::{PbufferSurface, SurfaceAttributesBuilder};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Driver {
    ctx: Context,
    painter: egui_glow::Painter,
    gl: Arc<glow::Context>,
    ui: Ui,
    size: Vec2,
    scale: f32,
    out: PathBuf,
    start: Instant,
    events: Vec<Event>,
    tree: Vec<(String, accesskit::Role, Rect)>,
    frames: u32,
    work: Duration,
    failed: usize,
}

impl Driver {
    fn frame(&mut self) {
        let t = Instant::now();
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.start.elapsed().as_secs_f64()),
            focused: true,
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        raw.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.scale);
        let ui = &mut self.ui;
        let out = self.ctx.run(raw, |ctx| ui.show(ctx));
        if let Some(u) = out.platform_output.accesskit_update {
            self.tree = u
                .nodes
                .iter()
                .filter_map(|(_, n)| {
                    let b = n.bounds()?;
                    let s = n.label().or_else(|| n.value())?.trim_end_matches("  ▾").to_string();
                    let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
                    Some((s, n.role(), r))
                })
                .collect();
        }
        let px = [(self.size.x * self.scale) as u32, (self.size.y * self.scale) as u32];
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        unsafe {
            self.gl.viewport(0, 0, px[0] as i32, px[1] as i32);
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.clear_color(0.02, 0.05, 0.04, 1.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        self.painter.paint_and_update_textures(px, out.pixels_per_point, &prims, &out.textures_delta);
        unsafe { self.gl.finish() };
        self.frames += 1;
        self.work += t.elapsed();
        std::thread::sleep(Duration::from_micros(16_000).saturating_sub(t.elapsed()));
    }

    fn run(&mut self, secs: f32) {
        let t = Instant::now();
        while t.elapsed().as_secs_f32() < secs {
            self.frame();
        }
    }

    fn shot(&mut self, name: &str) {
        self.frame();
        let px = [(self.size.x * self.scale) as u32, (self.size.y * self.scale) as u32];
        let img = self.painter.read_screen_rgba(px);
        let path = self.out.join(format!("{name}.png"));
        image::RgbaImage::from_raw(px[0], px[1], img.pixels.iter().flat_map(|c| c.to_array()).collect()).unwrap().save(&path).unwrap();
        let e = unsafe { self.gl.get_error() };
        self.check(&format!("{name}: no graphics errors"), e == glow::NO_ERROR);
    }

    fn check(&mut self, what: &str, ok: bool) {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        self.failed += !ok as usize;
    }

    fn at(&mut self, p: Pos2) {
        self.events.push(Event::PointerMoved(p));
        self.run(0.12);
    }
    fn press(&mut self, p: Pos2, pressed: bool) {
        self.events.push(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        self.frame();
    }
    fn click_at(&mut self, p: Pos2) {
        self.at(p);
        self.press(p, true);
        self.press(p, false);
        self.run(0.25);
    }
    fn has(&self, label: &str) -> bool {
        self.tree.iter().any(|t| t.0.contains(label))
    }
    /// Click the control with this exact name, preferring real controls to text.
    fn click(&mut self, label: &str) {
        let hit = self.tree.iter().filter(|t| t.0 == label).max_by_key(|t| !matches!(t.1, accesskit::Role::Label)).map(|t| t.2.center());
        match hit {
            Some(p) => self.click_at(p),
            None => {
                let names: Vec<&str> = self.tree.iter().map(|t| t.0.as_str()).take(60).collect();
                println!("     on screen: {names:?}");
                self.check(&format!("find \"{label}\""), false);
            }
        }
    }
    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
            self.frame();
        }
        self.run(0.2);
    }
    fn text(&mut self, s: &str) {
        self.events.push(Event::Text(s.into()));
        self.run(0.4);
    }
    fn node(&self, col: Col, part: &str) -> Option<Pos2> {
        let n = self.ui.scene.nodes.iter().find(|n| n.live && n.col == col && n.name.contains(part))?;
        Some(self.ui.stage.min + vec2(n.x, n.y))
    }
    fn click_node(&mut self, col: Col, part: &str) {
        match self.node(col, part) {
            Some(p) => self.click_at(p),
            None => self.check(&format!("find {part} in the picture"), false),
        }
    }
    fn live(&self, col: Col) -> Vec<String> {
        self.ui.scene.nodes.iter().filter(|n| n.live && n.col == col).map(|n| n.name.clone()).collect()
    }
}

pub fn run(args: Vec<String>) {
    let [out, scenario, rest @ ..] = &args[..] else { panic!("usage: --offscreen OUT_DIR SCENARIO [FILE]") };
    let (size, scale) = match scenario.as_str() {
        "speed" => (vec2(2560.0, 1566.0), 1.0),
        "small" => (vec2(860.0, 560.0), 1.0),
        "film" => (vec2(1280.0, 800.0), 1.0),
        _ => (vec2(1440.0, 900.0), 1.5),
    };
    let px = size * scale;
    let devices: Vec<Device> = Device::query_devices().expect("EGL devices").collect();
    let (display, config) = devices
        .iter()
        .filter_map(|d| unsafe { Display::with_device(d, None) }.ok())
        .find_map(|d| {
            let t = ConfigTemplateBuilder::new().with_surface_type(ConfigSurfaceTypes::PBUFFER).with_alpha_size(8).build();
            let c = unsafe { d.find_configs(t) }.ok()?.next()?;
            Some((d, c))
        })
        .expect("a usable graphics device");
    let context = unsafe { display.create_context(&config, &ContextAttributesBuilder::new().build(None)) }.expect("context");
    let (w, h) = (NonZeroU32::new(px.x as u32).unwrap(), NonZeroU32::new(px.y as u32).unwrap());
    let surface = unsafe { display.create_pbuffer_surface(&config, &SurfaceAttributesBuilder::<PbufferSurface>::new().build(w, h)) }.expect("surface");
    let _current = context.make_current(&surface).expect("current");
    let gl = Arc::new(unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) });
    println!("     {} / {}", unsafe { gl.get_parameter_string(glow::RENDERER) }, unsafe { gl.get_parameter_string(glow::VERSION) });

    let ctx = Context::default();
    ui::style(&ctx);
    ctx.enable_accesskit();
    let engine = Engine::new();
    let start = match scenario.as_str() {
        "file" => Start::File(PathBuf::from(&rest[0])),
        "live" | "capture" | "unlock" => Start::Live,
        _ => Start::Demo,
    };
    let mut ui = Ui::new(Some(&gl), engine, start);
    ui.forget_settings();
    let mut d = Driver {
        painter: egui_glow::Painter::new(gl.clone(), "", None, false).expect("painter"),
        ctx, gl, ui, size, scale, out: PathBuf::from(out), start: Instant::now(), events: vec![], tree: vec![], frames: 0,
        work: Duration::ZERO, failed: 0,
    };
    std::fs::create_dir_all(out).unwrap();
    match scenario.as_str() {
        "tour" => tour(&mut d),
        "views" => views(&mut d),
        "filters" => filters(&mut d),
        "file" => file(&mut d),
        "live" => live(&mut d),
        "capture" => capture(&mut d),
        "unlock" => unlock(&mut d),
        "film" => film(&mut d),
        "speed" => fast(&mut d),
        "small" => small(&mut d),
        s => panic!("no scenario called {s}"),
    }
    println!("{scenario}: {}", if d.failed == 0 { "all good".into() } else { format!("{} FAILED", d.failed) });
    std::process::exit((d.failed > 0) as i32);
}

fn tour(d: &mut Driver) {
    d.run(5.0);
    let names = ["Your apps", "The way out", "Where it goes", "Data on the move", "Just click"];
    for (i, n) in names.into_iter().enumerate() {
        let seen = d.has(n);
        d.check(&format!("tour step {} says \"{n}\"", i + 1), seen);
        d.run(1.6);
        d.shot(&format!("tour-{}", i + 1));
        d.click(if i < 4 { "Next" } else { "Start exploring" });
    }
    d.run(0.5);
    let gone = !d.has("Start exploring");
    d.check("tour ends", gone);
    d.click("Help");
    let open = d.has("How to read this");
    d.check("help opens", open);
    d.run(0.4);
    d.shot("help");
    d.click("Got it");
    let closed = !d.has("How to read this");
    d.check("help closes", closed);
}

fn views(d: &mut Driver) {
    d.click_skip();
    d.run(13.0);
    d.shot("flow");
    let gates = d.live(Col::Gate);
    d.check(&format!("each interface has a gate: {gates:?}"), gates.len() == 2);
    let p = d.node(Col::Site, "video").unwrap();
    d.at(p);
    d.run(0.6);
    d.shot("hover");
    d.click_node(Col::App, "Browser");
    d.run(1.2);
    let ok = d.has("Talks to") && d.ui.scene.focus == Some(Pick::Node(Col::App, "Browser".into()));
    d.check("clicking an app explains it", ok);
    d.shot("app");
    d.click("recipes.example");
    d.run(0.8);
    let ok = d.has("This is not locked. Anyone along the way could read it, so avoid typing passwords there.");
    d.check("unlocked traffic is called out", ok);
    d.shot("place");
    d.click("Close");
    d.click_node(Col::Gate, "VPN");
    d.run(0.8);
    let ok = d.has("A private tunnel. Traffic here is wrapped up and sent on through your normal connection.");
    d.check("clicking a gate explains the interface", ok);
    d.shot("gate");
    d.click("Close");
    d.click("Distance");
    d.run(3.5);
    d.shot("distance");
    let yaw = d.ui.scene.yaw;
    let c = d.ui.stage.center() + vec2(-300.0, 250.0);
    d.at(c);
    d.press(c, true);
    d.at(c + vec2(120.0, 0.0));
    d.press(c + vec2(120.0, 0.0), false);
    let turned = (d.ui.scene.yaw - yaw).abs() > 0.4;
    d.check("dragging turns the map", turned);
    d.key(Key::Num3);
    d.at(pos2(420.0, 3.0));
    d.run(3.5);
    d.shot("timeline");
    d.check("key 3 opens Timeline", d.ui.scene.view == 2);
}

fn filters(d: &mut Driver) {
    d.click_skip();
    d.run(9.0);
    let all = d.live(Col::Site).len();
    d.click("App");
    d.run(0.3);
    d.shot("filter-menu");
    d.click("Browser");
    d.key(Key::Escape);
    d.run(1.2);
    let apps = d.live(Col::App);
    d.check(&format!("app filter leaves {apps:?}"), apps == ["Browser"]);
    d.check("menu names the filter", d.has("App: Browser"));
    d.shot("filter-app");
    d.click("Clear filters");
    d.run(0.8);
    d.check("clearing brings everything back", d.live(Col::Site).len() >= all);

    d.click("Network");
    d.click("Wi-Fi  (wlan0)");
    d.key(Key::Escape);
    d.run(1.0);
    let g = d.live(Col::Gate);
    d.check(&format!("hiding Wi-Fi leaves {g:?}"), g == ["VPN"]);
    d.click("Clear filters");

    d.click("Where");
    d.click("On this computer");
    d.key(Key::Escape);
    d.run(6.5);
    let g = d.live(Col::Gate);
    d.check(&format!("this computer only: {g:?}"), g == ["Inside this computer"]);
    d.click("Clear filters");

    d.click("Direction");
    d.click("Only sent");
    d.key(Key::Escape);
    d.run(1.5);
    let quiet = d.ui.scene.nodes.iter().all(|n| n.down == 0.0);
    d.check("only sent shows nothing received", d.ui.filter.dir == Dir::Sent && quiet);
    d.click("Clear filters");

    d.click("Kind");
    let only = d.tree.iter().filter(|t| t.0 == "only").map(|t| t.2.center()).max_by(|a, b| a.y.total_cmp(&b.y));
    d.click_at(only.unwrap());
    d.key(Key::Escape);
    d.run(1.0);
    let s = d.live(Col::Site);
    d.check(&format!("only not locked: {s:?}"), !s.is_empty() && s.iter().all(|s| s.starts_with("recipes") || s.starts_with("packages")));
    d.click("Clear filters");

    d.key(Key::Slash);
    d.text("meet");
    d.run(1.0);
    let s = d.live(Col::Site);
    d.check(&format!("finding \"meet\" leaves {s:?}"), s == ["meet.example"]);
    d.text("zzz");
    d.run(1.5);
    d.check("nothing matches is survivable", d.live(Col::Site).is_empty());
    d.shot("no-match");
    d.click("Clear filters");

    d.key(Key::D);
    d.run(0.8);
    d.check("details lists connections", d.has("Through") && d.has("What it is"));
    d.shot("details");
    d.click("Received");
    d.click("Technical view");
    d.run(0.4);
    d.check("technical view adds addresses", d.has("Address") && d.has("Round trip"));
    d.shot("details-technical");
    d.click("Packets");
    d.check("packets explains itself without capture", d.has("Packets are the single parcels of data"));
    d.click("Close list");

    d.click("Pause");
    let t = d.ui.model.now();
    d.run(0.8);
    d.check("pause holds still", d.ui.model.now() == t && !d.ui.model.live);
    d.check("rewound view offers the way back", d.has("Back to live"));
    d.click("Back to live");
    d.run(0.4);
    d.check("back to live", d.ui.model.live && d.ui.model.last() - d.ui.model.now() < 400.0);
    let r = d.tree.iter().find(|t| t.0 == "Timeline" && t.1 == accesskit::Role::Slider).unwrap().2;
    let p = pos2(r.right() - 120.0, r.center().y);
    d.at(p);
    d.press(p, true);
    d.run(0.2);
    d.press(p, false);
    let behind = d.ui.model.last() - d.ui.model.now();
    d.check(&format!("dragging the timeline goes back {:.1} s", behind / 1000.0), behind > 3000.0);
}

fn file(d: &mut Driver) {
    d.run(6.0);
    d.click_skip();
    d.check("recording is loaded", d.ui.model.source.kind == Kind::File && !d.ui.model.source.loading);
    let s = d.live(Col::Site);
    d.check(&format!("places come from names in the traffic: {s:?}"), s.iter().any(|s| s == "weather.test"));
    d.click_node(Col::Site, "old.test");
    d.key(Key::D);
    d.click("Packets");
    d.run(0.6);
    d.shot("packets");
    let (row, n) = {
        let bottom = d.tree.iter().find(|t| t.0 == "Not locked").unwrap().2.top() - 40.0;
        let v: Vec<Pos2> = d.tree.iter().filter(|t| t.2.bottom() < bottom).filter(|t| t.0.starts_with("HTTP/1.1") || t.0.starts_with("GET ")).map(|t| t.2.center()).collect();
        (v.get(2).copied(), v.len())
    };
    d.check(&format!("{n} readable packet rows"), n > 2);
    if let Some(p) = row {
        d.click_at(p);
    }
    d.check("clicking a packet opens it", d.has("Inside this packet") && d.has("IPv4"));
    let ip = d.tree.iter().find(|t| t.0 == "IPv4").map(|t| t.2.center());
    if let Some(p) = ip {
        d.at(p);
    }
    d.run(0.4);
    d.shot("packet");
    d.key(Key::Escape);
    d.check("escape closes the packet", !d.has("Inside this packet"));
    d.key(Key::Escape);
    d.key(Key::Escape);
    d.ui.model.seek(d.ui.model.last());
    let sum: u64 = d.ui.model.log.iter().flat_map(|t| &t.f).map(|(_, c)| c[0] + c[2]).sum();
    let links: u64 = d.ui.model.links.iter().map(|l| l.m.bytes()).sum();
    d.check(&format!("totals agree after seeking: {sum} bytes"), sum == d.ui.model.total.bytes() && sum == links);
    let bad = std::env::temp_dir().join(format!("wireSHREK-bad-{}.pcap", std::process::id()));
    std::fs::write(&bad, "not a capture").unwrap();
    d.drop_file(bad.clone());
    d.check("a broken file is refused politely", d.has("Could not read") && d.ui.model.source.kind == Kind::File);
    std::fs::remove_file(bad).unwrap();
}

fn live(d: &mut Driver) {
    d.click_skip();
    let t = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(2));
        let _ = std::process::Command::new("curl").args(["-s", "-o", "/dev/null", "--limit-rate", "400k", "https://static.crates.io/crates/libc/libc-0.2.150.crate"]).status();
    });
    d.run(5.5);
    let (a, g) = (d.live(Col::App), d.live(Col::Gate));
    d.check(&format!("curl is seen among {a:?}"), a.iter().any(|a| a == "curl"));
    d.check(&format!("through {g:?}"), !g.is_empty());
    d.shot("live");
    d.click("Live traffic");
    d.run(0.3);
    d.shot("source-menu");
    d.check("offers packet capture or has it", d.has("Turn on packet capture") || d.has("Live traffic, every packet"));
    let _ = t.join();
}

fn capture(d: &mut Driver) {
    d.run(4.0);
    d.click_skip();
    let m = &d.ui.model;
    let (kind, err, n) = (m.source.kind, m.source.error.clone(), m.log.iter().map(|t| t.p.len()).sum::<usize>());
    let ports: Vec<u16> = m.flows.values().map(|f| f.info.rp).collect();
    let names: Vec<String> = m.links.iter().filter(|l| l.moved.is_none()).map(|l| format!("{} > {} > {}", l.app, m.via(l.via), l.site)).collect();
    d.check(&format!("capturing packets ({kind:?}, {err:?}, {n} packets) {names:?}"), kind == Kind::Packets && n > 10);
    println!("     ports {ports:?}");
    d.shot("capture");
    d.key(Key::D);
    d.click("Packets");
    d.run(0.8);
    d.shot("capture-packets");
}

/// Run with a stand-in `pkexec` that refuses first, then claims to agree.
fn unlock(d: &mut Driver) {
    d.click_skip();
    d.run(1.0);
    for (turn, expect) in [("refusing", "Permission was not given, so nothing changed."), ("a permission that does not work", "Packet capture stopped")] {
        d.click("Live traffic");
        d.click("Turn on packet capture");
        d.key(Key::Escape);
        d.run(2.5);
        d.check(&format!("{turn} is explained"), d.has(expect));
        let carries_on = d.ui.model.source.kind == Kind::Connections && !d.ui.scene.nodes.is_empty();
        d.check("live traffic carries on", carries_on);
        d.shot(if turn == "refusing" { "refused" } else { "ineffective" });
        d.click("Dismiss");
    }
}

/// A short clip through the three views, encoded with ffmpeg.
fn film(d: &mut Driver) {
    use std::io::Write;
    d.click_skip();
    d.at(pos2(640.0, 4.0));
    d.run(9.0);
    let px = [d.size.x as u32, d.size.y as u32];
    let mut enc = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", px[0], px[1]), "-r", "30", "-i", "-"])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "23", "-movflags", "+faststart"])
        .arg(d.out.join("demo.mp4"))
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("ffmpeg");
    let mut pipe = enc.stdin.take().unwrap();
    let start = Instant::now();
    for n in 0..540u32 {
        match n {
            150 => d.ui.select(Some(Pick::Node(Col::App, "Browser".into()))),
            240 => d.ui.select(None),
            255 => d.ui.scene.view = 1,
            405 => d.ui.scene.view = 2,
            _ => {}
        }
        d.frame();
        let img = d.painter.read_screen_rgba(px);
        pipe.write_all(&img.pixels.iter().flat_map(|c| c.to_array()).collect::<Vec<u8>>()).unwrap();
        std::thread::sleep(Duration::from_secs_f32((n + 1) as f32 / 30.0).saturating_sub(start.elapsed()));
    }
    drop(pipe);
    let ok = enc.wait().unwrap().success();
    d.check(&format!("clip made in {:.0} s", start.elapsed().as_secs_f32()), ok);
}

fn fast(d: &mut Driver) {
    d.click_skip();
    d.run(6.0);
    for v in 0..3 {
        d.ui.scene.view = v;
        d.run(2.5);
        (d.frames, d.work) = (0, Duration::ZERO);
        d.run(4.0);
        let ms = d.work.as_secs_f32() * 1000.0 / d.frames as f32;
        d.check(&format!("view {}: {ms:.1} ms a frame, {} packets in flight, {:.0}% resolution", v + 1, d.ui.scene.particle_count(), d.ui.quality() * 100.0), ms < 16.0);
    }
}

fn small(d: &mut Driver) {
    d.run(1.5);
    d.shot("small-tour");
    d.click_skip();
    d.run(7.0);
    d.shot("small");
}

impl Driver {
    fn click_skip(&mut self) {
        self.run(0.4);
        self.click("Skip");
    }
    fn drop_file(&mut self, p: PathBuf) {
        let ui = &mut self.ui;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            dropped_files: vec![egui::DroppedFile { path: Some(p), ..Default::default() }],
            ..Default::default()
        };
        let _ = self.ctx.run(raw, |ctx| ui.show(ctx));
        self.run(0.4);
    }
}
