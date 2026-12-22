import type { MeituTemplateBinding } from "@features/meitu-templates/templateBindings";
import {
  type GalleryFolder,
  galleryPhotos,
  indexFavoriteRecipes,
  nextGalleryIndex,
  prevGalleryIndex,
  reconcileGallerySelection,
} from "@features/photo-favorites/photoFavoritesModel";
import {
  duplicateMacro,
  EMPTY_MACRO_CHAIN,
  loadMacroRecipes,
  type ProjectMacroChain,
  saveMacroRecipes,
  withMacroChain,
} from "@features/project-macros/projectMacroModel";
import {
  EMPTY_TEMPLATE_CHAIN,
  loadTemplateRecipes,
  saveTemplateRecipes,
  withTemplateChain,
} from "@features/project-macros/projectTemplateModel";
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
  importProjectId: string | null;
  recipes: Record<string, AdjustmentRecipe>;
  templateSelection: MeituTemplateBinding[];
  setTemplateSelection: (
    update: (current: MeituTemplateBinding[]) => MeituTemplateBinding[]
  ) => void;
  viewMode: ViewMode;
  logs: string[];
  isProcessing: boolean;
  processingPhotoIds: string[];
  queuedPhotoIds: string[] | null;
  batchProgress: BatchProgress | null;
  progress: MeituProgress | null;
  selectPhoto: (id: string, mode: "single" | "toggle" | "range") => void;
  selectAllPhotos: () => void;
  selectPhotoArea: (ids: string[], additive: boolean) => void;
  beginPhotoUpdate: (photoIds?: string[]) => boolean;
  setPendingImportCount: (count: number, projectId: string) => void;
  appendImportedPhotos: (project: Project, remaining: number) => void;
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
  updateTemplateChain: (
    photoId: string,
    update: (chain: MeituTemplateBinding[]) => MeituTemplateBinding[]
  ) => void;
  assignTemplateChain: (sourcePhotoId: string, snapshot: MeituTemplateBinding[]) => boolean;
  selectNextPhoto: () => void;
  selectPrevPhoto: () => void;
  setViewMode: (mode: ViewMode) => void;
  addLog: (message: string) => void;
  setProcessing: (
    isProcessing: boolean,
    progress?: MeituProgress | null,
    processingPhotoId?: string | null,
    batchProgress?: BatchProgress | null,
    queuedPhotoIds?: string[] | null,
    processingPhotoIds?: string[]
  ) => void;
  setProgress: (progress: MeituProgress | null) => void;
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

  const persistTemplateRecipes = (projectId: string, recipes: EditorState["recipes"]) => {
    try {
      saveTemplateRecipes(projectId, recipes);
      set({ recipes });
      return true;
    } catch (error) {
      get().addLog(`Не удалось сохранить шаблоны проекта: ${String(error)}`);
      return false;
    }
  };

  // The picker may hold a snapshot from before an in-flight import finished.
  let latestImport: Project | null = null;

  return {
    project: null,
    setProject: (project) => {
      if (project && latestImport?.id === project.id) {
        if (get().importProjectId === project.id || latestImport.modifiedAt > project.modifiedAt) {
          project = latestImport.modifiedAt >= project.modifiedAt ? latestImport : project;
        } else {
          latestImport = null;
        }
      }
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
      if (project) {
        try {
          recipes = loadTemplateRecipes(
            project.id,
            photos.map((photo) => photo.id),
            recipes
          );
        } catch (error) {
          get().addLog(`Не удалось загрузить шаблоны проекта: ${String(error)}`);
        }
      }
      set({
        project,
        photos,
        galleryFolder: "all",
        recipes: indexFavoriteRecipes(photos, recipes),
        templateSelection:
          (activePhotoId && recipes[activePhotoId]?.templateChain) || EMPTY_TEMPLATE_CHAIN,
        activePhotoId,
        selectedPhotoIds: activePhotoId ? [activePhotoId] : [],
        selectionAnchorId: activePhotoId,
      });
    },
    photos: [],
    galleryFolder: "all",
    setGalleryFolder: (galleryFolder) =>
      set((state) => {
        if (state.galleryFolder === galleryFolder) return state;
        return {
          galleryFolder,
          ...reconcileGallerySelection(state.photos, galleryFolder, state),
        };
      }),
    activePhotoId: null,
    selectedPhotoIds: [],
    selectionAnchorId: null,
    isUpdatingPhotos: false,
    pendingImportCount: 0,
    importProjectId: null,
    recipes: {},
    templateSelection: EMPTY_TEMPLATE_CHAIN,
    setTemplateSelection: (update) =>
      set((state) =>
        state.isProcessing ? state : { templateSelection: update(state.templateSelection) }
      ),
    viewMode: "after",
    logs: [],
    isProcessing: false,
    processingPhotoIds: [],
    queuedPhotoIds: null,
    batchProgress: null,
    progress: null,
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
    setPendingImportCount: (pendingImportCount, importProjectId) =>
      set({ pendingImportCount, importProjectId }),
    finishPhotoUpdate: () =>
      set({ isUpdatingPhotos: false, pendingImportCount: 0, importProjectId: null }),
    appendImportedPhotos: (project, remaining) => {
      latestImport = project;
      set((state) => {
        if (state.importProjectId !== project.id) return state;
        if (state.project?.id !== project.id) return { pendingImportCount: remaining };
        const ids = new Set(state.photos.map((photo) => photo.id));
        const additions = project.photos.filter((photo) => !ids.has(photo.id));
        const photos = additions.length ? [...state.photos, ...additions] : state.photos;
        const first =
          state.activePhotoId === null
            ? galleryPhotos(photos, state.galleryFolder)[0]?.id
            : undefined;
        return {
          project: { ...state.project, modifiedAt: project.modifiedAt, photos },
          photos,
          pendingImportCount: remaining,
          ...(first
            ? { activePhotoId: first, selectedPhotoIds: [first], selectionAnchorId: first }
            : {}),
        };
      });
    },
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
        persistTemplateRecipes(project.id, recipes);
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
    updateTemplateChain: (photoId, update) => {
      const { project, photos, recipes, isProcessing } = get();
      if (!project || isProcessing || !photos.some((photo) => photo.id === photoId)) return;
      const existing = recipes[photoId];
      const chain = update(existing?.templateChain ?? EMPTY_TEMPLATE_CHAIN);
      persistTemplateRecipes(project.id, {
        ...recipes,
        [photoId]: withTemplateChain(photoId, existing, chain),
      });
    },
    assignTemplateChain: (sourcePhotoId, chain) => {
      const { project, photos, recipes, selectedPhotoIds } = get();
      if (!project || !photos.some((photo) => photo.id === sourcePhotoId)) return false;
      if (!selectedPhotoIds.length || !chain.length) return false;
      const next = {
        ...recipes,
        [sourcePhotoId]: withTemplateChain(sourcePhotoId, recipes[sourcePhotoId], chain),
      };
      for (const id of selectedPhotoIds) {
        if (id === sourcePhotoId) continue;
        next[id] = withTemplateChain(id, recipes[id], chain);
      }
      if (!persistTemplateRecipes(project.id, next)) return false;
      get().addLog(`Шаблоны сохранены для фото: ${selectedPhotoIds.length}`);
      return true;
    },
    selectNextPhoto: () =>
      set((state) => {
        const photos = galleryPhotos(state.photos, state.galleryFolder);
        if (photos.length === 0) return state;
        const idx = photos.findIndex((p) => p.id === state.activePhotoId);
        return { activePhotoId: photos[nextGalleryIndex(idx, photos.length)].id };
      }),
    selectPrevPhoto: () =>
      set((state) => {
        const photos = galleryPhotos(state.photos, state.galleryFolder);
        if (photos.length === 0) return state;
        const idx = photos.findIndex((p) => p.id === state.activePhotoId);
        return { activePhotoId: photos[prevGalleryIndex(idx, photos.length)].id };
      }),
    setViewMode: (viewMode) => set({ viewMode }),
    addLog: (message) =>
      set((state) => {
        const time = new Date().toLocaleTimeString("ru-RU", { hour12: false });
        return {
          logs: [...state.logs.slice(-49), `[${time}] ${message}`],
        };
      }),
    setProcessing: (
      isProcessing,
      progress = null,
      processingPhotoId = null,
      batchProgress = null,
      queuedPhotoIds = null,
      processingPhotoIds = processingPhotoId ? [processingPhotoId] : []
    ) => set({ isProcessing, progress, processingPhotoIds, batchProgress, queuedPhotoIds }),
    setProgress: (progress) => set({ progress }),
  };
});
