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

export interface BridgeStatus {
  adbReady: boolean;
  adbTarget: string;
  adbConnectError: string;
  wsaRunning: boolean;
  meituPid: string;
}

async function loggedInvoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  console.log(`[Apricot][tauri] -> ${command}`, args);
  try {
    const result = await invoke<T>(command, args);
    console.log(`[Apricot][tauri] <- ${command}: ok`);
    return result;
  } catch (error) {
    console.error(`[Apricot][tauri] !! ${command}:`, error);
    throw error;
  }
}

export async function ensureMeituLaunched(): Promise<boolean> {
  return loggedInvoke<boolean>("ensure_meitu_launched");
}

export async function pickPhotos(): Promise<PhotoItem[]> {
  return invoke<PhotoItem[]>("pick_photos");
}

export async function openPhotoInMeitu(
  path: string,
  params: MeituAutoParams,
  calibration = false
): Promise<MeituProcessResult> {
  return loggedInvoke<MeituProcessResult>("open_photo_in_meitu", { path, params, calibration });
}

export async function applyMeituAuto(params: MeituAutoParams): Promise<MeituProcessResult> {
  return loggedInvoke<MeituProcessResult>("apply_meitu_auto", { ...params });
}

export async function saveMeituPhoto(): Promise<MeituProcessResult> {
  return loggedInvoke<MeituProcessResult>("save_meitu_photo");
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

export const stopMeitu = () => loggedInvoke<void>("stop_meitu");

export const deleteProject = (projectId: string) => invoke<void>("delete_project", { projectId });
export const deleteProjectPhoto = (projectId: string, photoId: string) =>
  invoke<Project>("delete_project_photo", { projectId, photoId });

export interface MeituMacroStep {
  x: number;
  y: number;
  delayMs: number;
  type?: "tap" | "swipe";
  x2?: number;
  y2?: number;
  durationMs?: number;
}
export const getMeituPreview = (afterAction = false) =>
  loggedInvoke<{ bytes: number[]; width: number; height: number }>("meitu_preview", {
    afterAction,
  });
export const tapMeituPreview = (x: number, y: number) =>
  loggedInvoke<void>("meitu_preview_tap", { x, y });
export const startMeituLiveCapture = (id: string) =>
  invoke<void>("start_meitu_live_capture", { id });
export const getMeituLiveFrame = (id: string) => invoke<ArrayBuffer>("meitu_live_frame", { id });
export const stopMeituLiveCapture = (id: string) => invoke<void>("stop_meitu_live_capture", { id });
export const swipeMeituPreview = (
  x: number,
  y: number,
  x2: number,
  y2: number,
  durationMs: number
) => loggedInvoke<void>("meitu_preview_swipe", { x, y, x2, y2, durationMs });
export const replayMeituMacro = (steps: MeituMacroStep[], width: number, height: number) =>
  loggedInvoke<void>("replay_meitu_macro", { steps, width, height });

export const getMacroReferencePhoto = () => loggedInvoke<string>("macro_reference_photo");
export const checkBridgeStatus = () => loggedInvoke<BridgeStatus>("check_bridge_status");
