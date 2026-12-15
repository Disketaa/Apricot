import type { AdjustmentRecipe, PhotoItem, ViewMode } from "@shared/types";
import { create } from "zustand";

interface RetouchCoords {
  rx: number;
  ry: number;
}

const DEFAULT_RETOUCH_COORDS: RetouchCoords = { rx: 0.9892, ry: 0.9478 };

function loadRetouchCoords(): RetouchCoords {
  try {
    const raw = localStorage.getItem("apricot_retouch_coords");
    if (!raw) return DEFAULT_RETOUCH_COORDS;
    const parsed = JSON.parse(raw) as Partial<RetouchCoords>;
    if (typeof parsed.rx === "number" && typeof parsed.ry === "number") {
      return { rx: parsed.rx, ry: parsed.ry };
    }
  } catch {
    // ignore storage errors
  }
  return DEFAULT_RETOUCH_COORDS;
}

interface EditorState {
  photos: PhotoItem[];
  activePhotoId: string | null;
  recipes: Record<string, AdjustmentRecipe>;
  activeToolId: string;
  viewMode: ViewMode;
  logs: string[];
  calibrationTarget: "retouch" | null;
  retouchCoords: RetouchCoords;
  setPhotos: (photos: PhotoItem[]) => void;
  setActivePhotoId: (id: string | null) => void;
  setActiveToolId: (id: string) => void;
  setViewMode: (mode: ViewMode) => void;
  addLog: (message: string) => void;
  setCalibrationTarget: (target: "retouch" | null) => void;
  setRetouchCoords: (coords: RetouchCoords) => void;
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
  calibrationTarget: null,
  retouchCoords: loadRetouchCoords(),
  setPhotos: (photos) =>
    set({
      photos,
      activePhotoId: photos.length > 0 ? photos[0].id : null,
    }),
  setActivePhotoId: (activePhotoId) => set({ activePhotoId }),
  setActiveToolId: (activeToolId) => set({ activeToolId }),
  setViewMode: (viewMode) => set({ viewMode }),
  addLog: (message) =>
    set((state) => {
      const time = new Date().toLocaleTimeString("ru-RU", { hour12: false });
      return {
        logs: [...state.logs.slice(-49), `[${time}] ${message}`],
      };
    }),
  setCalibrationTarget: (calibrationTarget) => set({ calibrationTarget }),
  setRetouchCoords: (retouchCoords) => {
    try {
      localStorage.setItem("apricot_retouch_coords", JSON.stringify(retouchCoords));
    } catch {
      // ignore storage errors
    }
    set({ retouchCoords });
  },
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
