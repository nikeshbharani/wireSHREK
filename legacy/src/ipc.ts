// Thin wrappers around Tauri's IPC so components never touch the raw API.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  CaptureStatus,
  InterfaceInfo,
  NameResolved,
  PacketRecord,
} from "./types";

export function listInterfaces(): Promise<InterfaceInfo[]> {
  return invoke<InterfaceInfo[]>("list_interfaces");
}

export function startCapture(iface: string): Promise<void> {
  return invoke<void>("start_capture", { iface });
}

export function stopCapture(): Promise<void> {
  return invoke<void>("stop_capture");
}

export function captureStatus(): Promise<CaptureStatus> {
  return invoke<CaptureStatus>("capture_status");
}

/** Subscribe to batches of freshly captured packets. */
export function onPacketBatch(
  cb: (batch: PacketRecord[]) => void
): Promise<UnlistenFn> {
  return listen<PacketRecord[]>("packet-batch", (e) => cb(e.payload));
}

/** Subscribe to reverse-DNS name updates. */
export function onNameResolved(
  cb: (n: NameResolved) => void
): Promise<UnlistenFn> {
  return listen<NameResolved>("name-resolved", (e) => cb(e.payload));
}

/** Subscribe to capture errors surfaced by the backend. */
export function onCaptureError(cb: (msg: string) => void): Promise<UnlistenFn> {
  return listen<string>("capture-error", (e) => cb(e.payload));
}

/** Subscribe to the capture-stopped signal. */
export function onCaptureStopped(cb: (iface: string) => void): Promise<UnlistenFn> {
  return listen<string>("capture-stopped", (e) => cb(e.payload));
}
