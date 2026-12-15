import type { MeituProgress } from "@shared/lib/tauri";
import type { AdjustmentRecipe, PhotoItem, ViewMode } from "@shared/types";
import { create } from "zustand";

interface EditorState {
  photos: PhotoItem[];
  activePhotoId: string | null;
  recipes: Record<string, AdjustmentRecipe>;
  activeToolId: string;
  viewMode: ViewMode;
  logs: string[];
  selectedPresetId: string | null;
  isProcessing: boolean;
  progress: MeituProgress | null;
  setPhotos: (photos: PhotoItem[]) => void;
  setActivePhotoId: (id: string | null) => void;
  setProcessedPath: (photoId: string, processedPath: string) => void;
  setActiveToolId: (id: string) => void;
  setViewMode: (mode: ViewMode) => void;
  addLog: (message: string) => void;
  setSelectedPresetId: (id: string | null) => void;
  setProcessing: (isProcessing: boolean, progress?: MeituProgress | null) => void;
  setProgress: (progress: MeituProgress | null) => void;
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
  activeToolId: "meitu",
  viewMode: "after",
  logs: [],
  selectedPresetId: "standard",
  isProcessing: false,
  progress: null,
  setPhotos: (photos) =>
    set({
      photos,
      activePhotoId: photos.length > 0 ? photos[0].id : null,
    }),
  setActivePhotoId: (activePhotoId) => set({ activePhotoId }),
  setProcessedPath: (photoId, processedPath) =>
    set((state) => ({
      photos: state.photos.map((photo) =>
        photo.id === photoId ? { ...photo, processedPath } : photo
      ),
    })),
  setActiveToolId: (activeToolId) => set({ activeToolId }),
  setViewMode: (viewMode) => set({ viewMode }),
  addLog: (message) =>
    set((state) => {
      const time = new Date().toLocaleTimeString("ru-RU", { hour12: false });
      return {
        logs: [...state.logs.slice(-49), `[${time}] ${message}`],
      };
    }),
  setSelectedPresetId: (selectedPresetId) => set({ selectedPresetId }),
  setProcessing: (isProcessing, progress = null) => set({ isProcessing, progress }),
  setProgress: (progress) => set({ progress }),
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
