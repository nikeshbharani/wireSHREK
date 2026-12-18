//! wireSHREK: see your network traffic flow, live.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod demo;
mod engine;
mod gl;
mod model;
mod net;
#[cfg(any(target_os = "macos", test))]
mod nettop;
#[cfg(all(feature = "offscreen", target_os = "linux"))]
mod offscreen;
mod packets;
mod parse;
mod scene;
#[cfg(target_os = "linux")]
mod sockets;
mod ui;
mod words;

use eframe::egui;
use std::path::PathBuf;

const HELP: &str = "\
wireSHREK: see your network traffic flow, live.

  wireSHREK                 show live traffic
  wireSHREK FILE.pcap       play back a recording
  wireSHREK --demo          show made-up traffic

Options:
  --no-dns       do not look up names for addresses
";

struct Window(ui::Ui);

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.0.show(ctx);
    }
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.02, 0.05, 0.04, 1.0]
    }
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("wireSHREK: {msg}");
    std::process::exit(1)
}

fn main() {
    let (mut dns, mut start) = (true, ui::Start::Live);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--capture-helper" => return packets::helper(),
            #[cfg(all(feature = "offscreen", target_os = "linux"))]
            "--offscreen" => return offscreen::run(args.collect()),
            "-h" | "--help" => return print!("{HELP}"),
            "--demo" => start = ui::Start::Demo,
            "--no-dns" => dns = false,
            f if !f.starts_with('-') => start = ui::Start::File(PathBuf::from(f)),
            _ => die(format!("unknown option {a} (try --help)")),
        }
    }
    let engine = engine::Engine::new();
    if dns {
        engine.enable_reverse_dns();
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("wireSHREK")
            .with_app_id("wireSHREK")
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([860.0, 560.0])
            .with_icon(icon),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let made = eframe::run_native("wireSHREK", options, Box::new(|cc| {
        ui::style(&cc.egui_ctx);
        Ok(Box::new(Window(ui::Ui::new(cc.gl.as_deref(), engine, start))))
    }));
    if let Err(e) = made {
        die(format!("could not open a window: {e}"));
    }
}
