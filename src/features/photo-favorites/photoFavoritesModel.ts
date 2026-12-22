import type { AdjustmentRecipe, PhotoItem, ToolModule } from "@shared/types";

export type GalleryFolder = "all" | "favorites" | "processed" | "unprocessed";

export interface GallerySelection {
  activePhotoId: string | null;
  selectionAnchorId: string | null;
  selectedPhotoIds: string[];
}

export const photoFavoritesModule = {
  id: "photo-favorites",
  name: "Понравившиеся",
  iconName: "Heart",
  controls: [],
  defaultValues: { liked: false },
} as const satisfies ToolModule;

export function galleryPhotos(photos: PhotoItem[], folder: GalleryFolder) {
  if (folder === "favorites") return photos.filter((photo) => photo.liked);
  if (folder === "processed") return photos.filter((photo) => Boolean(photo.processedPath));
  if (folder === "unprocessed") return photos.filter((photo) => !photo.processedPath);
  return photos;
}

export function nextGalleryIndex(index: number, length: number) {
  return index < 0 ? 0 : (index + 1) % length;
}

export function prevGalleryIndex(index: number, length: number) {
  return index < 0 ? length - 1 : (index - 1 + length) % length;
}

export function reconcileGallerySelection(
  photos: PhotoItem[],
  folder: GalleryFolder,
  selection: GallerySelection
): GallerySelection {
  const visible = galleryPhotos(photos, folder);
  const ids = new Set(visible.map((photo) => photo.id));
  const activePhotoId =
    selection.activePhotoId && ids.has(selection.activePhotoId)
      ? selection.activePhotoId
      : (visible[0]?.id ?? null);
  const selectedPhotoIds = selection.selectedPhotoIds.filter((id) => ids.has(id));
  return {
    activePhotoId,
    selectionAnchorId: activePhotoId,
    selectedPhotoIds: selectedPhotoIds.length
      ? selectedPhotoIds
      : activePhotoId
        ? [activePhotoId]
        : [],
  };
}

export function indexFavoriteRecipes(
  photos: PhotoItem[],
  existing: Readonly<Partial<Record<string, AdjustmentRecipe>>>
) {
  const recipes: Record<string, AdjustmentRecipe> = {};
  const moduleId = photoFavoritesModule.id;
  for (const { id, liked } of photos) {
    const recipe = existing[id];
    if (liked) {
      recipes[id] = {
        photoId: id,
        version: 1,
        ...recipe,
        modules: { ...recipe?.modules, [moduleId]: { liked: true } },
      };
    } else if (recipe) {
      const modules = { ...recipe.modules };
      delete modules[moduleId];
      if (
        recipe.macroChain?.length ||
        recipe.templateChain?.length ||
        Object.keys(modules).length
      ) {
        recipes[id] = { ...recipe, modules };
      }
    }
  }
  return recipes;
}
