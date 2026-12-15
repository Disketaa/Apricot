import type { MeituProgress } from "@shared/lib/tauri";
import type { AdjustmentRecipe, PhotoItem, Project, ViewMode } from "@shared/types";
import { create } from "zustand";

export interface BatchProgress {
  current: number;
  total: number;
}

interface EditorState {
  project: Project | null;
  setProject: (project: Project | null) => void;
  photos: PhotoItem[];
  activePhotoId: string | null;
  recipes: Record<string, AdjustmentRecipe>;
  activeToolId: string;
  viewMode: ViewMode;
  logs: string[];
  selectedPresetId: string | null;
  isProcessing: boolean;
  processingPhotoId: string | null;
  batchProgress: BatchProgress | null;
  progress: MeituProgress | null;
  setPhotos: (photos: PhotoItem[]) => void;
  setActivePhotoId: (id: string | null) => void;
  selectNextPhoto: () => void;
  selectPrevPhoto: () => void;
  setProcessedPath: (photoId: string, processedPath: string) => void;
  setActiveToolId: (id: string) => void;
  setViewMode: (mode: ViewMode) => void;
  addLog: (message: string) => void;
  setSelectedPresetId: (id: string | null) => void;
  setProcessing: (
    isProcessing: boolean,
    progress?: MeituProgress | null,
    processingPhotoId?: string | null,
    batchProgress?: BatchProgress | null
  ) => void;
  setProgress: (progress: MeituProgress | null) => void;
  updateRecipeValue: (
    photoId: string,
    moduleId: string,
    key: string,
    value: number | boolean | string
  ) => void;
}

export const useEditorStore = create<EditorState>((set) => ({
  project: null,
  setProject: (project) =>
    set({ project, photos: project?.photos ?? [], activePhotoId: project?.photos[0]?.id ?? null }),
  photos: [],
  activePhotoId: null,
  recipes: {},
  activeToolId: "meitu",
  viewMode: "after",
  logs: [],
  selectedPresetId: "standard",
  isProcessing: false,
  processingPhotoId: null,
  batchProgress: null,
  progress: null,
  setPhotos: (photos) =>
    set({
      photos,
      activePhotoId: photos.length > 0 ? photos[0].id : null,
    }),
  setActivePhotoId: (activePhotoId) => set({ activePhotoId }),
  selectNextPhoto: () =>
    set((state) => {
      if (state.photos.length === 0) return state;
      const idx = state.photos.findIndex((p) => p.id === state.activePhotoId);
      const nextIdx = idx < 0 ? 0 : Math.min(state.photos.length - 1, idx + 1);
      return { activePhotoId: state.photos[nextIdx].id };
    }),
  selectPrevPhoto: () =>
    set((state) => {
      if (state.photos.length === 0) return state;
      const idx = state.photos.findIndex((p) => p.id === state.activePhotoId);
      const prevIdx = idx <= 0 ? 0 : idx - 1;
      return { activePhotoId: state.photos[prevIdx].id };
    }),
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
  setProcessing: (isProcessing, progress = null, processingPhotoId = null, batchProgress = null) =>
    set({ isProcessing, progress, processingPhotoId, batchProgress }),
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
