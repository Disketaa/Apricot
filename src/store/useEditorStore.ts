import { create } from "zustand";

import type { AdjustmentRecipe, PhotoItem, ViewMode } from "@shared/types";

interface EditorState {
  photos: PhotoItem[];
  activePhotoId: string | null;
  recipes: Record<string, AdjustmentRecipe>;
  activeToolId: string;
  viewMode: ViewMode;
  setPhotos: (photos: PhotoItem[]) => void;
  setActivePhotoId: (id: string | null) => void;
  setActiveToolId: (id: string) => void;
  setViewMode: (mode: ViewMode) => void;
  updateRecipeValue: (
    photoId: string,
    moduleId: string,
    key: string,
    value: number | boolean | string
  ) => void;
}

export const useEditorStore = create<EditorState>((set) => ({
  photos: [],
  activePhotoId: null,
  recipes: {},
  activeToolId: "studio-demo",
  viewMode: "after",
  setPhotos: (photos) =>
    set({
      photos,
      activePhotoId: photos.length > 0 ? photos[0].id : null,
    }),
  setActivePhotoId: (activePhotoId) => set({ activePhotoId }),
  setActiveToolId: (activeToolId) => set({ activeToolId }),
  setViewMode: (viewMode) => set({ viewMode }),
  updateRecipeValue: (photoId, moduleId, key, value) =>
    set((state) => {
      const existing = state.recipes[photoId] ?? {
        photoId,
        version: 1,
        modules: {},
      };
      const existingModule = existing.modules[moduleId] ?? {};
      return {
        recipes: {
          ...state.recipes,
          [photoId]: {
            ...existing,
            modules: {
              ...existing.modules,
              [moduleId]: {
                ...existingModule,
                [key]: value,
              },
            },
          },
        },
      };
    }),
}));
