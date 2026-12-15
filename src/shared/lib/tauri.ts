import type { PhotoItem } from "@shared/types";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface MeituProgress {
  stage: string;
  percent: number;
  etaSeconds: number;
}

export interface MeituProcessResult {
  processedPath: string | null;
  logs: string[];
}

export interface MeituAutoParams {
  face: number;
  looks: number;
  concealer: number;
  texture: number;
  filter: number;
}

export async function ensureMeituLaunched(): Promise<boolean> {
  return invoke<boolean>("ensure_meitu_launched");
}

export async function pickPhoto(): Promise<PhotoItem | null> {
  return invoke<PhotoItem | null>("pick_photo");
}

export async function openPhotoInMeitu(
  path: string,
  params: MeituAutoParams
): Promise<MeituProcessResult> {
  return invoke<MeituProcessResult>("open_photo_in_meitu", { path, ...params });
}

export async function applyMeituAuto(params: MeituAutoParams): Promise<MeituProcessResult> {
  return invoke<MeituProcessResult>("apply_meitu_auto", { ...params });
}

export async function saveMeituPhoto(): Promise<MeituProcessResult> {
  return invoke<MeituProcessResult>("save_meitu_photo");
}

export function onMeituProgress(handler: (progress: MeituProgress) => void): Promise<UnlistenFn> {
  return listen<MeituProgress>("meitu://progress", (event) => handler(event.payload));
}
