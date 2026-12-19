import {
  type GalleryFolder,
  galleryPhotos,
  indexFavoriteRecipes,
} from "@features/photo-favorites/photoFavoritesModel";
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
  estimatedEndAt?: number;
}

interface EditorState {
  project: Project | null;
  setProject: (project: Project | null) => void;
  photos: PhotoItem[];
  galleryFolder: GalleryFolder;
  setGalleryFolder: (folder: GalleryFolder) => void;
  activePhotoId: string | null;
  selectedPhotoIds: string[];
  selectionAnchorId: string | null;
  isUpdatingPhotos: boolean;
  pendingImportCount: number;
  recipes: Record<string, AdjustmentRecipe>;
  viewMode: ViewMode;
  logs: string[];
  selectedPresetId: string | null;
  isProcessing: boolean;
  processingPhotoIds: string[];
  queuedPhotoIds: string[] | null;
  batchProgress: BatchProgress | null;
  progress: MeituProgress | null;
  setPhotos: (photos: PhotoItem[]) => void;
  setActivePhotoId: (id: string | null) => void;
  selectPhoto: (id: string, mode: "single" | "toggle" | "range") => void;
  selectAllPhotos: () => void;
  selectPhotoArea: (ids: string[], additive: boolean) => void;
  beginPhotoUpdate: (photoIds?: string[]) => boolean;
  setPendingImportCount: (count: number) => void;
  finishPhotoUpdate: () => void;
  syncProjectPhotos: (
    project: Project,
    selectImported?: boolean,
    updatedPhotoIds?: string[]
  ) => number;
  updateMacroChain: (
    photoId: string,
    update: (chain: ProjectMacroChain) => ProjectMacroChain
  ) => void;
  assignMacroChain: (sourcePhotoId: string, snapshot: ProjectMacroChain) => boolean;
  selectNextPhoto: () => void;
  selectPrevPhoto: () => void;
  setProcessedPath: (photoId: string, processedPath: string) => void;
  setViewMode: (mode: ViewMode) => void;
  addLog: (message: string) => void;
  setSelectedPresetId: (id: string | null) => void;
  setProcessing: (
    isProcessing: boolean,
    progress?: MeituProgress | null,
    processingPhotoId?: string | null,
    batchProgress?: BatchProgress | null,
    queuedPhotoIds?: string[] | null,
    processingPhotoIds?: string[]
  ) => void;
  setProgress: (progress: MeituProgress | null) => void;
  updateRecipeValue: (
    photoId: string,
    moduleId: string,
    key: string,
    value: number | boolean | string
  ) => void;
}

export function isPhotoLocked(
  state: Pick<EditorState, "isProcessing" | "processingPhotoIds" | "queuedPhotoIds">,
  photoId: string
) {
  return (
    state.isProcessing &&
    (state.queuedPhotoIds === null ||
      state.processingPhotoIds.includes(photoId) ||
      state.queuedPhotoIds.includes(photoId))
  );
}

export const useEditorStore = create<EditorState>((set, get) => {
  const saveRecipes = (projectId: string, recipes: EditorState["recipes"]) => {
    set({ recipes });
    try {
      saveMacroRecipes(projectId, recipes);
      return true;
    } catch (error) {
      get().addLog(`Не удалось сохранить сценарии проекта: ${String(error)}`);
      return false;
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
          get().addLog(`Не удалось загрузить сценарии проекта: ${String(error)}`);
        }
      }
      set({
        project,
        photos,
        galleryFolder: "all",
        recipes: indexFavoriteRecipes(photos, recipes),
        activePhotoId,
        selectedPhotoIds: activePhotoId ? [activePhotoId] : [],
        selectionAnchorId: activePhotoId,
        pendingImportCount: 0,
      });
    },
    photos: [],
    galleryFolder: "all",
    setGalleryFolder: (galleryFolder) =>
      set((state) => {
        if (state.galleryFolder === galleryFolder) return state;
        const photos = galleryPhotos(state.photos, galleryFolder);
        const ids = new Set(photos.map((photo) => photo.id));
        const activePhotoId =
          state.activePhotoId && ids.has(state.activePhotoId)
            ? state.activePhotoId
            : (photos[0]?.id ?? null);
        const selection = state.selectedPhotoIds.filter((id) => ids.has(id));
        return {
          galleryFolder,
          activePhotoId,
          selectionAnchorId: activePhotoId,
          selectedPhotoIds: selection.length ? selection : activePhotoId ? [activePhotoId] : [],
        };
      }),
    activePhotoId: null,
    selectedPhotoIds: [],
    selectionAnchorId: null,
    isUpdatingPhotos: false,
    pendingImportCount: 0,
    recipes: {},
    viewMode: "after",
    logs: [],
    selectedPresetId: "standard",
    isProcessing: false,
    processingPhotoIds: [],
    queuedPhotoIds: null,
    batchProgress: null,
    progress: null,
    setPhotos: (photos) =>
      set({
        photos,
        galleryFolder: "all",
        recipes: indexFavoriteRecipes(photos, get().recipes),
        activePhotoId: photos.length > 0 ? photos[0].id : null,
        selectedPhotoIds: photos.length > 0 ? [photos[0].id] : [],
        selectionAnchorId: photos[0]?.id ?? null,
      }),
    setActivePhotoId: (activePhotoId) =>
      set((state) => ({
        activePhotoId,
        galleryFolder:
          activePhotoId &&
          state.galleryFolder === "favorites" &&
          !state.photos.find((photo) => photo.id === activePhotoId)?.liked
            ? "all"
            : state.galleryFolder,
      })),
    selectPhoto: (id, mode) =>
      set((state) => {
        const photos = galleryPhotos(state.photos, state.galleryFolder);
        const index = photos.findIndex((photo) => photo.id === id);
        if (index < 0) return state;
        if (mode === "range") {
          const anchorId = state.selectionAnchorId ?? state.activePhotoId ?? id;
          const anchorIndex = photos.findIndex((photo) => photo.id === anchorId);
          const start = anchorIndex < 0 ? index : anchorIndex;
          return {
            activePhotoId: state.activePhotoId ?? id,
            selectionAnchorId: photos[start].id,
            selectedPhotoIds: photos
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
      set((state) => ({
        selectedPhotoIds: galleryPhotos(state.photos, state.galleryFolder).map((photo) => photo.id),
      })),
    selectPhotoArea: (ids, additive) =>
      set((state) => {
        const selected = new Set(additive ? [...state.selectedPhotoIds, ...ids] : ids);
        return {
          selectedPhotoIds: galleryPhotos(state.photos, state.galleryFolder)
            .filter((photo) => selected.has(photo.id))
            .map((photo) => photo.id),
        };
      }),
    beginPhotoUpdate: (photoIds) => {
      const state = get();
      if (!state.project || state.isUpdatingPhotos) return false;
      if (
        photoIds?.some(
          (id) => !state.photos.some((photo) => photo.id === id) || isPhotoLocked(state, id)
        )
      )
        return false;
      if (!photoIds && state.isProcessing) return false;
      set({ isUpdatingPhotos: true });
      return true;
    },
    setPendingImportCount: (pendingImportCount) => set({ pendingImportCount }),
    finishPhotoUpdate: () => set({ isUpdatingPhotos: false, pendingImportCount: 0 }),
    syncProjectPhotos: (project, selectImported = false, updatedPhotoIds) => {
      const state = get();
      if (state.project?.id !== project.id) return 0;
      if (updatedPhotoIds) {
        // Batch export and gallery edits can return their project snapshots out of order.
        const updates = new Map(project.photos.map((photo) => [photo.id, photo]));
        const changed = new Set(updatedPhotoIds);
        project = {
          ...state.project,
          photos: state.photos.flatMap((photo) => {
            if (!changed.has(photo.id)) return [photo];
            const updated = updates.get(photo.id);
            return updated ? [updated] : [];
          }),
        };
      }
      const previousIds = new Set(state.photos.map((photo) => photo.id));
      const ids = new Set(project.photos.map((photo) => photo.id));
      const imported = project.photos.filter((photo) => !previousIds.has(photo.id));
      const firstImportedId = selectImported ? imported[0]?.id : undefined;
      const galleryFolder = firstImportedId ? "all" : state.galleryFolder;
      const visible = galleryPhotos(project.photos, galleryFolder);
      const visibleIds = new Set(visible.map((photo) => photo.id));
      const previousIndex = galleryPhotos(state.photos, state.galleryFolder).findIndex(
        (photo) => photo.id === state.activePhotoId
      );
      const activePhotoId =
        firstImportedId ??
        (state.activePhotoId && visibleIds.has(state.activePhotoId)
          ? state.activePhotoId
          : (visible[Math.max(0, Math.min(previousIndex, visible.length - 1))]?.id ?? null));
      const selectedPhotoIds = firstImportedId
        ? imported.map((photo) => photo.id)
        : state.selectedPhotoIds.filter((id) => visibleIds.has(id));
      const selectionAnchorId =
        firstImportedId ??
        (state.selectionAnchorId && visibleIds.has(state.selectionAnchorId)
          ? state.selectionAnchorId
          : activePhotoId);
      const recipes = indexFavoriteRecipes(project.photos, state.recipes);
      set({
        project,
        photos: project.photos,
        galleryFolder,
        recipes,
        activePhotoId,
        selectedPhotoIds,
        selectionAnchorId,
        pendingImportCount: selectImported ? 0 : state.pendingImportCount,
      });
      if (Object.keys(state.recipes).some((id) => !ids.has(id))) {
        saveRecipes(project.id, recipes);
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
    assignMacroChain: (sourcePhotoId, chain) => {
      const { project, photos, recipes, selectedPhotoIds } = get();
      if (!project || !photos.some((photo) => photo.id === sourcePhotoId)) return false;
      if (!selectedPhotoIds.length || !chain.length) return false;
      const next = {
        ...recipes,
        [sourcePhotoId]: withMacroChain(sourcePhotoId, recipes[sourcePhotoId], chain),
      };
      for (const id of selectedPhotoIds) {
        if (id === sourcePhotoId) continue;
        next[id] = withMacroChain(id, recipes[id], chain.map(duplicateMacro));
      }
      if (!saveRecipes(project.id, next)) return false;
      get().addLog(`Сценарии сохранены для фото: ${selectedPhotoIds.length}`);
      return true;
    },
    selectNextPhoto: () =>
      set((state) => {
        const photos = galleryPhotos(state.photos, state.galleryFolder);
        if (photos.length === 0) return state;
        const idx = photos.findIndex((p) => p.id === state.activePhotoId);
        const nextIdx = idx < 0 ? 0 : Math.min(photos.length - 1, idx + 1);
        return { activePhotoId: photos[nextIdx].id };
      }),
    selectPrevPhoto: () =>
      set((state) => {
        const photos = galleryPhotos(state.photos, state.galleryFolder);
        if (photos.length === 0) return state;
        const idx = photos.findIndex((p) => p.id === state.activePhotoId);
        const prevIdx = idx <= 0 ? 0 : idx - 1;
        return { activePhotoId: photos[prevIdx].id };
      }),
    setProcessedPath: (photoId, processedPath) =>
      set((state) => ({
        photos: state.photos.map((photo) =>
          photo.id === photoId ? { ...photo, processedPath } : photo
        ),
      })),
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
      batchProgress = null,
      queuedPhotoIds = null,
      processingPhotoIds = processingPhotoId ? [processingPhotoId] : []
    ) => set({ isProcessing, progress, processingPhotoIds, batchProgress, queuedPhotoIds }),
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
