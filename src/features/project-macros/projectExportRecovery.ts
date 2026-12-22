import type { Project } from "@shared/types";

export function findPersistedProjectExportPath(
  project: Project,
  photoId: string
): string | undefined {
  return project.photos.find((photo) => photo.id === photoId)?.processedPath;
}

export const MAX_RUNTIME_RECOVERY_ATTEMPTS = 3;

export function shouldStopProjectRuntime(message: string): boolean {
  return message.includes("Meitu Android runtime lost:");
}

export function isProjectRuntimeLoss(error: unknown): boolean {
  return shouldStopProjectRuntime(error instanceof Error ? error.message : String(error));
}

export function isRetryableRuntimeRecovery(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error);
  return /^\[WSA recovery\] (?:reconnect|display):/.test(message);
}
