import type { PhotoItem } from "@shared/types";

export function getProjectUndoCount(photo: PhotoItem): number {
  if (!photo.processedPath) return 0;
  const count = photo.undoCount ?? 1;
  return Number.isSafeInteger(count) && count >= 0 ? count : 0;
}

export function projectUndoSelection(photos: PhotoItem[], selectedIds: string[]) {
  const selected = new Set(selectedIds);
  const targets = photos.filter((photo) => selected.has(photo.id));
  const counts = new Set(targets.map(getProjectUndoCount));
  return {
    photos: targets,
    count:
      targets.length !== selected.size || counts.size > 1
        ? null
        : (counts.values().next().value ?? 0),
  };
}
