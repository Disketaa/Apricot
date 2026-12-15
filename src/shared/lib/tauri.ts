import type { PhotoItem, Project } from "@shared/types";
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

export async function pickPhotos(): Promise<PhotoItem[]> {
  return invoke<PhotoItem[]>("pick_photos");
}

export async function openPhotoInMeitu(
  path: string,
  params: MeituAutoParams,
  calibration = false
): Promise<MeituProcessResult> {
  return invoke<MeituProcessResult>("open_photo_in_meitu", { path, params, calibration });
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

export const listProjects = () => invoke<Project[]>("list_projects");
export const createProject = (name: string) => invoke<Project>("create_project", { name });
export const importProjectPhotos = (projectId: string, photos: PhotoItem[]) =>
  invoke<Project>("import_project_photos", { projectId, photos });
export const saveProjectResult = (projectId: string, photoId: string, source: string) =>
  invoke<Project>("save_project_result", { projectId, photoId, source });

export const stopMeitu = () => invoke<void>("stop_meitu");

export const deleteProject = (projectId: string) => invoke<void>("delete_project", { projectId });
export const deleteProjectPhoto = (projectId: string, photoId: string) => invoke<Project>("delete_project_photo", { projectId, photoId });

export interface MeituMacroStep { x: number; y: number; delayMs: number }
export const getMeituPreview = () => invoke<{ bytes: number[]; width: number; height: number }>("meitu_preview");
export const tapMeituPreview = (x: number, y: number) => invoke<void>("meitu_preview_tap", { x, y });
export const replayMeituMacro = (steps: MeituMacroStep[], width: number, height: number) => invoke<void>("replay_meitu_macro", { steps, width, height });

export const getMacroReferencePhoto = () => invoke<string>("macro_reference_photo");
