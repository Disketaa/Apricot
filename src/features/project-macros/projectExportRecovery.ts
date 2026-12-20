import type { Project } from "@shared/types";

export function findPersistedProjectExportPath(
  project: Project,
  photoId: string
): string | undefined {
  return project.photos.find((photo) => photo.id === photoId)?.processedPath;
}

export function shouldStopProjectRuntime(hostStored: boolean, message: string): boolean {
  return !hostStored && message.includes("Meitu Android runtime lost:");
}
