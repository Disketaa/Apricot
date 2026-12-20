import type { Project } from "@shared/types";

export function findPersistedProjectExportPath(
  project: Project,
  photoId: string
): string | undefined {
  return project.photos.find((photo) => photo.id === photoId)?.processedPath;
}

export function shouldStopProjectRuntime(message: string): boolean {
  return message.includes("Meitu Android runtime lost:");
}
