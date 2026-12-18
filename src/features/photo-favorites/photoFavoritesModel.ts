import type { AdjustmentRecipe, PhotoItem, ToolModule } from "@shared/types";

export type GalleryFolder = "all" | "favorites";

export const photoFavoritesModule = {
  id: "photo-favorites",
  name: "Понравившиеся",
  iconName: "Heart",
  controls: [],
  defaultValues: { liked: false },
} as const satisfies ToolModule;

export function galleryPhotos(photos: PhotoItem[], folder: GalleryFolder) {
  return folder === "favorites" ? photos.filter((photo) => photo.liked) : photos;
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
      if (recipe.macroChain?.length || Object.keys(modules).length) {
        recipes[id] = { ...recipe, modules };
      }
    }
  }
  return recipes;
}
