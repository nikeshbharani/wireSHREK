//! Live capture engine.
//!
//! A capture runs on its own OS thread so the UI never blocks. Packets are
//! dissected, batched, and pushed to the frontend as Tauri events. A second
//! worker thread performs blocking reverse-DNS lookups and emits name updates
//! as they arrive, so the hot capture path stays fast.

use crate::dissect;
use crate::model::{EndpointKind, PacketRecord};
use crate::naming;
use crossbeam_channel::{bounded, Sender};
use parking_lot::Mutex;
use serde::Serialize;
use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// Flush a batch once it reaches this many packets ...
const BATCH_MAX: usize = 64;
/// ... or once this much time has elapsed, whichever comes first.
const BATCH_INTERVAL: Duration = Duration::from_millis(100);

/// Payload for the `name-resolved` event.
#[derive(Clone, Serialize)]
struct NameResolved {
    ip: String,
    name: String,
}

/// Owns the running capture thread and lets the UI stop it.
#[derive(Default)]
pub struct CaptureManager {
    inner: Mutex<Option<Running>>,
}

struct Running {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
    iface: String,
}

impl CaptureManager {
    /// True if a capture is currently active.
    pub fn is_running(&self) -> bool {
        self.inner.lock().is_some()
    }

    /// The interface currently being captured, if any.
    pub fn current_iface(&self) -> Option<String> {
        self.inner.lock().as_ref().map(|r| r.iface.clone())
    }

    /// Start capturing on `iface`, emitting events through `app`. Any existing
    /// capture is stopped first.
    pub fn start(&self, app: AppHandle, iface: String) -> Result<(), String> {
        self.stop();

        // Refresh which IPs count as "You" for this session.
        naming::set_local_ips(crate::interfaces::local_addresses());

        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let iface_thread = iface.clone();
        let app_thread = app.clone();

        let handle = std::thread::Builder::new()
            .name("wireshrek-capture".into())
            .spawn(move || {
                if let Err(e) = capture_loop(app_thread.clone(), &iface_thread, stop_thread) {
                    let _ = app_thread.emit("capture-error", e);
                }
                let _ = app_thread.emit("capture-stopped", &iface_thread);
            })
            .map_err(|e| e.to_string())?;

        *self.inner.lock() = Some(Running { stop, handle, iface });
        Ok(())
    }

    /// Signal the capture thread to stop and wait for it to finish.
    pub fn stop(&self) {
        if let Some(running) = self.inner.lock().take() {
            running.stop.store(true, Ordering::SeqCst);
            let _ = running.handle.join();
        }
    }
}

/// The blocking capture loop, run on the capture thread.
fn capture_loop(app: AppHandle, iface: &str, stop: Arc<AtomicBool>) -> Result<(), String> {
    let device = pcap::Device::list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|d| d.name == iface)
        .ok_or_else(|| format!("interface '{iface}' not found"))?;

    // immediate_mode delivers packets as they arrive; timeout lets us poll the
    // stop flag even when the network is idle.
    let mut cap = pcap::Capture::from_device(device)
        .map_err(|e| e.to_string())?
        .promisc(true)
        .immediate_mode(true)
        .timeout(100)
        .open()
        .map_err(|e| format!("failed to open {iface}: {e} (need capture privileges?)"))?;

    let linktype = cap.get_datalink().0;

    // Spawn the reverse-DNS worker and keep a sender to feed it addresses.
    let dns_tx = spawn_dns_worker(app.clone());
    let mut queued: HashSet<String> = HashSet::new();

    let counter = AtomicU64::new(0);
    let mut batch: Vec<PacketRecord> = Vec::with_capacity(BATCH_MAX);
    let mut last_flush = Instant::now();

    while !stop.load(Ordering::SeqCst) {
        match cap.next_packet() {
            Ok(packet) => {
                let id = counter.fetch_add(1, Ordering::Relaxed);
                if let Some(rec) = dissect::dissect(id, iface, linktype, packet.data) {
                    queue_dns(&rec, &mut queued, &dns_tx);
                    batch.push(rec);
                }
            }
            Err(pcap::Error::TimeoutExpired) => {}
            Err(e) => return Err(e.to_string()),
        }

        if batch.len() >= BATCH_MAX || last_flush.elapsed() >= BATCH_INTERVAL {
            flush(&app, &mut batch, &mut last_flush);
        }
    }

    flush(&app, &mut batch, &mut last_flush);
    Ok(())
}

/// Emit and clear the current batch if it holds anything.
fn flush(app: &AppHandle, batch: &mut Vec<PacketRecord>, last_flush: &mut Instant) {
    if !batch.is_empty() {
        let _ = app.emit("packet-batch", &*batch);
        batch.clear();
    }
    *last_flush = Instant::now();
}

/// Queue an endpoint for reverse-DNS if it's worth naming and not already seen.
fn queue_dns(rec: &PacketRecord, queued: &mut HashSet<String>, tx: &Sender<IpAddr>) {
    for ep in [&rec.src, &rec.dst] {
        let worth_it = matches!(ep.kind, EndpointKind::Remote | EndpointKind::Local);
        if worth_it && ep.name.is_none() && queued.insert(ep.ip.clone()) {
            if let Ok(ip) = ep.ip.parse::<IpAddr>() {
                // Non-blocking; drop silently if the worker is backed up.
                let _ = tx.try_send(ip);
            }
        }
    }
}

/// Start the reverse-DNS worker thread. Returns a sender for addresses to look
/// up; resolved names are emitted as `name-resolved` events.
fn spawn_dns_worker(app: AppHandle) -> Sender<IpAddr> {
    let (tx, rx) = bounded::<IpAddr>(1024);
    std::thread::Builder::new()
        .name("wireshrek-dns".into())
        .spawn(move || {
            while let Ok(ip) = rx.recv() {
                if let Some(name) = naming::resolve_blocking(ip) {
                    let _ = app.emit(
                        "name-resolved",
                        NameResolved { ip: ip.to_string(), name },
                    );
                }
            }
        })
        .expect("spawn dns worker");
    tx
}
