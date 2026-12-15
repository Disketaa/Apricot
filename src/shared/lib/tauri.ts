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
