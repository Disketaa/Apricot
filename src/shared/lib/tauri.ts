import type { PhotoItem } from "@shared/types";
import { invoke } from "@tauri-apps/api/core";

export async function invokeCommand<T>(
  command: string,
  args?: Record<string, unknown>
): Promise<T> {
  return invoke<T>(command, args);
}

export async function captureMeituPreview(): Promise<ArrayBuffer> {
  return invoke<ArrayBuffer>("capture_meitu_preview");
}

export async function pickPhoto(): Promise<PhotoItem | null> {
  return invoke<PhotoItem | null>("pick_photo");
}

export async function openPhotoInMeitu(
  path: string,
  retouchRx?: number,
  retouchRy?: number
): Promise<string[]> {
  return invoke<string[]>("open_photo_in_meitu", { path, retouchRx, retouchRy });
}

export interface MeituAutoParams {
  face: number;
  looks: number;
  concealer: number;
  texture: number;
  filter: number;
}

export async function applyMeituAuto(params: MeituAutoParams): Promise<string[]> {
  return invoke<string[]>("apply_meitu_auto", { ...params });
}
