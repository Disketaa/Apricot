import {
  duplicateMacro,
  EMPTY_MACRO_CHAIN,
  loadMacroRecipes,
  type ProjectMacroChain,
  saveMacroRecipes,
  withMacroChain,
} from "@features/project-macros/projectMacroModel";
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
  selectedPhotoIds: string[];
  selectionAnchorId: string | null;
  isUpdatingPhotos: boolean;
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
  selectPhoto: (id: string, mode: "single" | "toggle" | "range") => void;
  selectAllPhotos: () => void;
  selectPhotoArea: (ids: string[], additive: boolean) => void;
  beginPhotoUpdate: () => boolean;
  finishPhotoUpdate: () => void;
  syncProjectPhotos: (project: Project, selectImported?: boolean) => number;
  updateMacroChain: (
    photoId: string,
    update: (chain: ProjectMacroChain) => ProjectMacroChain
  ) => void;
  assignMacroChain: (sourcePhotoId: string) => void;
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

export const useEditorStore = create<EditorState>((set, get) => {
  const saveRecipes = (projectId: string, recipes: EditorState["recipes"]) => {
    set({ recipes });
    try {
      saveMacroRecipes(projectId, recipes);
    } catch (error) {
      get().addLog(`Не удалось сохранить цепочку макросов: ${String(error)}`);
    }
  };

  return {
    project: null,
    setProject: (project) => {
      const photos = project?.photos ?? [];
      const activePhotoId = photos[0]?.id ?? null;
      let recipes: EditorState["recipes"] = {};
      if (project) {
        try {
          recipes = loadMacroRecipes(
            project.id,
            photos.map((photo) => photo.id)
          );
        } catch (error) {
          get().addLog(`Не удалось загрузить цепочки макросов: ${String(error)}`);
        }
      }
      set({
        project,
        photos,
        recipes,
        activePhotoId,
        selectedPhotoIds: activePhotoId ? [activePhotoId] : [],
        selectionAnchorId: activePhotoId,
      });
    },
    photos: [],
    activePhotoId: null,
    selectedPhotoIds: [],
    selectionAnchorId: null,
    isUpdatingPhotos: false,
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
        selectedPhotoIds: photos.length > 0 ? [photos[0].id] : [],
        selectionAnchorId: photos[0]?.id ?? null,
      }),
    setActivePhotoId: (activePhotoId) => set({ activePhotoId }),
    selectPhoto: (id, mode) =>
      set((state) => {
        const index = state.photos.findIndex((photo) => photo.id === id);
        if (index < 0) return state;
        if (mode === "range") {
          const anchorId = state.selectionAnchorId ?? state.activePhotoId ?? id;
          const anchorIndex = state.photos.findIndex((photo) => photo.id === anchorId);
          const start = anchorIndex < 0 ? index : anchorIndex;
          return {
            activePhotoId: state.activePhotoId ?? id,
            selectionAnchorId: state.photos[start].id,
            selectedPhotoIds: state.photos
              .slice(Math.min(start, index), Math.max(start, index) + 1)
              .map((photo) => photo.id),
          };
        }
        const selected = new Set(state.selectedPhotoIds);
        if (mode === "single") selected.clear();
        if (selected.has(id)) selected.delete(id);
        else selected.add(id);
        return {
          activePhotoId: mode === "single" ? id : (state.activePhotoId ?? id),
          selectionAnchorId: id,
          selectedPhotoIds: [...selected],
        };
      }),
    selectAllPhotos: () =>
      set((state) => ({ selectedPhotoIds: state.photos.map((photo) => photo.id) })),
    selectPhotoArea: (ids, additive) =>
      set((state) => {
        const selected = new Set(additive ? [...state.selectedPhotoIds, ...ids] : ids);
        return {
          selectedPhotoIds: state.photos
            .filter((photo) => selected.has(photo.id))
            .map((photo) => photo.id),
        };
      }),
    beginPhotoUpdate: () => {
      const state = get();
      if (!state.project || state.isUpdatingPhotos || state.isProcessing) return false;
      set({ isUpdatingPhotos: true });
      return true;
    },
    finishPhotoUpdate: () => set({ isUpdatingPhotos: false }),
    syncProjectPhotos: (project, selectImported = false) => {
      const state = get();
      if (state.project?.id !== project.id) return 0;
      const previousIds = new Set(state.photos.map((photo) => photo.id));
      const ids = new Set(project.photos.map((photo) => photo.id));
      const imported = project.photos.filter((photo) => !previousIds.has(photo.id));
      const firstImportedId = selectImported ? imported[0]?.id : undefined;
      const previousIndex = state.photos.findIndex((photo) => photo.id === state.activePhotoId);
      const activePhotoId =
        firstImportedId ??
        (state.activePhotoId && ids.has(state.activePhotoId)
          ? state.activePhotoId
          : (project.photos[Math.max(0, Math.min(previousIndex, project.photos.length - 1))]?.id ??
            null));
      const selectedPhotoIds = firstImportedId
        ? imported.map((photo) => photo.id)
        : state.selectedPhotoIds.filter((id) => ids.has(id));
      const selectionAnchorId =
        firstImportedId ??
        (state.selectionAnchorId && ids.has(state.selectionAnchorId)
          ? state.selectionAnchorId
          : activePhotoId);
      set({ project, photos: project.photos, activePhotoId, selectedPhotoIds, selectionAnchorId });
      const recipeEntries = Object.entries(state.recipes);
      const remaining = recipeEntries.filter(([id]) => ids.has(id));
      if (remaining.length !== recipeEntries.length) {
        saveRecipes(project.id, Object.fromEntries(remaining));
      }
      return imported.length;
    },
    updateMacroChain: (photoId, update) => {
      const { project, photos, recipes } = get();
      if (!project || !photos.some((photo) => photo.id === photoId)) return;
      const existing = recipes[photoId];
      const chain = update(existing?.macroChain ?? EMPTY_MACRO_CHAIN);
      saveRecipes(project.id, { ...recipes, [photoId]: withMacroChain(photoId, existing, chain) });
    },
    assignMacroChain: (sourcePhotoId) => {
      const { project, photos, recipes, selectedPhotoIds } = get();
      if (!project || !photos.some((photo) => photo.id === sourcePhotoId)) return;
      const targets = selectedPhotoIds.filter((id) => id !== sourcePhotoId);
      const chain = recipes[sourcePhotoId]?.macroChain ?? EMPTY_MACRO_CHAIN;
      if (!targets.length || !chain.length) return;
      const next = { ...recipes };
      for (const id of targets) {
        next[id] = withMacroChain(id, recipes[id], chain.map(duplicateMacro));
      }
      saveRecipes(project.id, next);
      get().addLog(`Цепочка назначена фото: ${targets.length}`);
    },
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
    setProcessing: (
      isProcessing,
      progress = null,
      processingPhotoId = null,
      batchProgress = null
    ) => set({ isProcessing, progress, processingPhotoId, batchProgress }),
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
  };
});
