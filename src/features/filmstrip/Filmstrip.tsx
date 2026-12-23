import { PhotoFavoriteAction } from "@features/photo-favorites/PhotoFavorites";
import { galleryPhotos } from "@features/photo-favorites/photoFavoritesModel";
import { classifyProcessingStage } from "@features/project-macros/processingProgress";
import { ProjectApplyAction } from "@features/project-macros/ProjectApplyAction";
import { deleteProjectPhoto, restoreProjectPhoto } from "@shared/lib/tauri";
import type { PhotoItem } from "@shared/types";
import { StudioConfirmDialog, StudioIconButton } from "@shared/ui";
import { Images, RotateCcw, Trash2 } from "lucide-react";
import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import { isPhotoLocked, useEditorStore } from "@/store/useEditorStore";

import { GalleryCard } from "./GalleryCard";
import { GALLERY_TILE, galleryLine, galleryTilePosition } from "./galleryGridLayout";
import { GalleryScrollIndicator } from "./GalleryScrollIndicator";
import { GalleryTabs } from "./GalleryTabs";
import { usePhotoSelectionGallery } from "./PhotoSelectionSurface";
import { getProjectUndoCount, projectUndoSelection } from "./projectUndoSelection";
import { useGalleryGrid } from "./useGalleryGrid";

export const Filmstrip = React.memo(function Filmstrip() {
  const [deleting, setDeleting] = useState<PhotoItem[] | null>(null);
  const [undoBusy, setUndoBusy] = useState(false);
  const [undoError, setUndoError] = useState<{ selection: string; message: string } | null>(null);
  const [undoBatch, setUndoBatch] = useState<{
    projectId: string;
    photos: PhotoItem[];
    count: number;
    total: number;
  } | null>(null);
  const [undoBatchError, setUndoBatchError] = useState("");
  const [showFocusOutline, setShowFocusOutline] = useState(true);
  const [selectionFlash, setSelectionFlash] = useState(0);
  const previousSelection = useRef<string | null>(null);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [deleteError, setDeleteError] = useState("");
  const project = useEditorStore((state) => state.project);
  const projectPhotos = useEditorStore((state) => state.photos);
  const folder = useEditorStore((state) => state.galleryFolder);
  const photos = useMemo(() => galleryPhotos(projectPhotos, folder), [projectPhotos, folder]);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const pendingImportCount = useEditorStore((state) =>
    state.galleryFolder === "all" && state.project?.id === state.importProjectId
      ? state.pendingImportCount
      : 0
  );
  const processingPhotoIds = useEditorStore((state) => state.processingPhotoIds);
  const queuedPhotoIds = useEditorStore((state) => state.queuedPhotoIds);
  const initializing = useEditorStore(
    (state) =>
      state.isProcessing &&
      state.batchProgress?.current === 0 &&
      classifyProcessingStage(state.progress?.stage) === "preparing"
  );
  const selectPhoto = useEditorStore((state) => state.selectPhoto);
  const selectAllPhotos = useEditorStore((state) => state.selectAllPhotos);
  const selectPhotoArea = useEditorStore((state) => state.selectPhotoArea);
  const { footerRef, scrollRef, rowRef, previewSelection } = usePhotoSelectionGallery();
  const actionsRef = useRef<HTMLDivElement>(null);
  const [dockedActionsLeft, setDockedActionsLeft] = useState<number | null>(null);
  const persistedSelection = useMemo(() => new Set(selectedIds), [selectedIds]);
  const selected = previewSelection ?? persistedSelection;
  const queuedIds = useMemo(
    () => (queuedPhotoIds ? new Set(queuedPhotoIds) : null),
    [queuedPhotoIds]
  );
  const undoSelection = useMemo(
    () => projectUndoSelection(photos, selectedIds),
    [photos, selectedIds]
  );
  const deletablePhotos = useMemo(
    () =>
      undoSelection.photos.filter(
        (photo) =>
          !isUpdatingPhotos &&
          !isPhotoLocked({ isProcessing, processingPhotoIds, queuedPhotoIds }, photo.id)
      ),
    [undoSelection, isUpdatingPhotos, isProcessing, processingPhotoIds, queuedPhotoIds]
  );
  const undoCount = undoSelection.count;
  const canUndo =
    undoCount !== null &&
    undoCount > 0 &&
    !undoBusy &&
    undoSelection.photos.length > 0 &&
    undoSelection.photos.length === deletablePhotos.length;
  const undoSelectionKey = useMemo(
    () => undoSelection.photos.map((photo) => photo.id).join("|"),
    [undoSelection]
  );
  const currentUndoError =
    undoError?.selection === undoSelectionKey ? undoError.message : undefined;
  const activeIndex = useMemo(
    () => photos.findIndex((photo) => photo.id === activePhotoId),
    [photos, activePhotoId]
  );
  const itemCount = photos.length + pendingImportCount;

  const { areaRef, columns, columnStep, horizontal, range, virtualizer } = useGalleryGrid(
    scrollRef,
    itemCount,
    activeIndex,
    JSON.stringify([project?.id, folder])
  );
  const extent = virtualizer.getTotalSize();
  const virtualIndices = virtualizer.getVirtualItems().flatMap(({ index }) => {
    const start = index * (columns || 1);
    return Array.from({ length: Math.min(columns || 1, itemCount - start) }, (_, i) => start + i);
  });

  useLayoutEffect(() => {
    const footer = footerRef.current;
    const actions = actionsRef.current;
    const tabs = footer?.querySelector<HTMLElement>('[role="tablist"]');
    if (!footer || !actions || !tabs) return;

    const fitActions = () => {
      const halfWidth = actions.offsetWidth / 2;
      // Leave space for the tab drag's 10px elastic edge.
      const minCenter = tabs.offsetLeft + tabs.offsetWidth + 16 + halfWidth;
      const maxCenter = footer.clientWidth - 12 - halfWidth;
      setDockedActionsLeft(minCenter <= maxCenter ? minCenter : null);
    };

    fitActions();
    let width: number | undefined;
    let frame = 0;
    const observer = new ResizeObserver((entries) => {
      let changed = false;
      for (const entry of entries) {
        if (entry.target !== footer) changed = true;
        else if (width !== entry.contentRect.width) {
          width = entry.contentRect.width;
          changed = true;
        }
      }
      if (!changed || frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        fitActions();
      });
    });
    observer.observe(footer);
    observer.observe(tabs);
    observer.observe(actions);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [footerRef]);

  const selectionKey = selectedIds.join("|");
  useEffect(() => {
    if (previousSelection.current !== null && previousSelection.current !== selectionKey) {
      setSelectionFlash((value) => value + 1);
    }
    previousSelection.current = selectionKey;
  }, [selectionKey]);

  const requestDelete = () => {
    if (!deletablePhotos.length) return;
    setDeleteError("");
    setDeleting(deletablePhotos);
  };

  const confirmDelete = async () => {
    const { beginPhotoUpdate, finishPhotoUpdate, syncProjectPhotos } = useEditorStore.getState();
    if (!project || !deleting || deleteBusy || !beginPhotoUpdate(deleting.map(({ id }) => id)))
      return;
    setDeleteBusy(true);
    setDeleteError("");
    try {
      for (const photo of deleting) {
        syncProjectPhotos(await deleteProjectPhoto(project.id, photo.id), false, [photo.id]);
        setDeleting((remaining) => remaining?.filter((item) => item.id !== photo.id) ?? null);
      }
      setDeleting(null);
    } catch (error) {
      setDeleteError(String(error));
    } finally {
      finishPhotoUpdate();
      setDeleteBusy(false);
    }
  };

  const undoLastEdit = async (targetProjectId: string, targets: PhotoItem[], group: boolean) => {
    const state = useEditorStore.getState();
    const { beginPhotoUpdate, finishPhotoUpdate, syncProjectPhotos, setViewMode, addLog } = state;
    const targetKey = targets.map((photo) => photo.id).join("|");
    const fail = (message: string) => {
      if (group) setUndoBatchError(message);
      else setUndoError({ selection: targetKey, message });
      addLog(`Не удалось отменить изменение: ${message}`);
    };
    if (
      undoBusy ||
      state.project?.id !== targetProjectId ||
      targets.some((target) => {
        const current = state.photos.find((photo) => photo.id === target.id);
        return (
          !current ||
          current.processedPath !== target.processedPath ||
          getProjectUndoCount(current) !== getProjectUndoCount(target)
        );
      })
    ) {
      fail("Состояние фотографий изменилось. Выберите их заново.");
      return;
    }
    if (!beginPhotoUpdate(targets.map(({ id }) => id))) {
      fail("Фотографии сейчас недоступны для отката.");
      return;
    }
    setUndoBusy(true);
    setUndoError(null);
    setUndoBatchError("");
    let completed = 0;
    try {
      for (const photo of targets) {
        const updated = await restoreProjectPhoto(targetProjectId, photo.id);
        syncProjectPhotos(updated, false, [photo.id]);
        completed++;
        if (group) {
          setUndoBatch((batch) =>
            batch ? { ...batch, photos: batch.photos.filter((item) => item.id !== photo.id) } : null
          );
        }
      }
      if (useEditorStore.getState().project?.id === targetProjectId) setViewMode("after");
      if (group) setUndoBatch(null);
    } catch (error) {
      const alreadyCompleted =
        group && undoBatch ? undoBatch.total - undoBatch.photos.length + completed : completed;
      const prefix =
        group && alreadyCompleted ? `Откат выполнен для ${alreadyCompleted} фото. ` : "";
      fail(prefix + String(error));
    } finally {
      finishPhotoUpdate();
      setUndoBusy(false);
    }
  };

  const requestUndo = () => {
    if (!project || !canUndo || undoCount === null) return;
    setUndoBatchError("");
    setUndoBatch({
      projectId: project.id,
      photos: undoSelection.photos,
      count: undoCount,
      total: undoSelection.photos.length,
    });
  };

  return (
    <footer
      ref={footerRef}
      onClick={(event) => {
        const target = event.target as Element;
        if (
          !event.currentTarget.contains(target) ||
          target.closest('[role="option"], button, dialog, [data-gallery-actions]')
        )
          return;
        const scroll = scrollRef.current;
        if (
          scroll?.contains(target) &&
          event.clientX >= scroll.getBoundingClientRect().left + scroll.clientWidth
        )
          return;
        selectPhotoArea([], false);
      }}
      className="relative flex h-full w-full shrink-0 flex-col"
    >
      {deleting && (
        <StudioConfirmDialog
          title={deleting.length === 1 ? "Удалить фотографию?" : "Удалить выделенные фотографии?"}
          description={`Из проекта будет удалено фото: ${deleting.length}. Исходные и обработанные файлы останутся на диске.`}
          busy={deleteBusy}
          error={deleteError}
          onCancel={() => setDeleting(null)}
          onConfirm={() => void confirmDelete()}
        />
      )}
      {undoBatch && (
        <StudioConfirmDialog
          title={
            undoBatch.photos.length === 1
              ? "Отменить последнее изменение?"
              : "Отменить последнее изменение выбранных фото?"
          }
          description={
            undoBatch.photos.length === 1
              ? `Вернётся предыдущая версия фото. Останется откатов: ${undoBatch.count - 1}.`
              : `У ${undoBatch.photos.length} фото будет отменено по одному изменению. У каждого фото останется ${undoBatch.count - 1} доступных откатов.`
          }
          confirmLabel={
            undoBatch.photos.length === 1
              ? "Отменить изменение"
              : `Отменить для ${undoBatch.photos.length} фото`
          }
          busyLabel="Отмена изменений..."
          busy={undoBusy}
          error={undoBatchError}
          onCancel={() => setUndoBatch(null)}
          onConfirm={() => void undoLastEdit(undoBatch.projectId, undoBatch.photos, true)}
        />
      )}
      {currentUndoError && (
        <span role="alert" className="sr-only">
          {currentUndoError}
        </span>
      )}
      <div className="flex min-h-0 flex-1 flex-col gap-2">
        <div
          ref={actionsRef}
          data-gallery-actions
          style={
            dockedActionsLeft === null ? undefined : { left: `max(50%, ${dockedActionsLeft}px)` }
          }
          className={`absolute left-1/2 flex h-12 max-w-[calc(100%-24px)] -translate-x-1/2 items-center gap-4 rounded-xl border border-white/[0.12] bg-[#1C1C1E]/95 px-3 shadow-xl  transition-opacity duration-[220ms] inert:pointer-events-none inert:opacity-0 motion-reduce:transition-none ${dockedActionsLeft === null ? "bottom-full mb-1" : "bottom-[calc(100%-24px)]"}`}
        >
          <div className="flex shrink-0 items-center gap-4 text-xs font-medium text-white/60 tabular-nums">
            <span
              className="flex items-center gap-1 whitespace-nowrap"
              title="Текущее фото / всего фото"
              aria-label={`Фото ${activeIndex >= 0 ? activeIndex + 1 : 0} из ${photos.length}`}
            >
              <span>
                № {activeIndex >= 0 ? activeIndex + 1 : 0} из {photos.length}
              </span>
            </span>
            <span
              className="flex items-center gap-1 whitespace-nowrap"
              title={`Выделено фото: ${selectedIds.length}`}
              aria-label={`Выделено фото: ${selectedIds.length}`}
            >
              <Images size={16} strokeWidth={1.5} aria-hidden="true" />
              <span
                key={selectionFlash}
                className={selectionFlash > 0 ? "selection-count-flash" : undefined}
              >
                {selectedIds.length}
              </span>
            </span>
          </div>
          <div className="flex min-w-0 items-center gap-2">
            <ProjectApplyAction />
            <PhotoFavoriteAction />
            <div className="relative inline-flex">
              <StudioIconButton
                icon={RotateCcw}
                label={
                  currentUndoError ||
                  (undoCount === null
                    ? "Для группового Undo выберите фото с одинаковым количеством откатов"
                    : undoSelection.photos.length > 1
                      ? `Отменить последнее изменение у ${undoSelection.photos.length} фото (${undoCount})`
                      : `Отменить последнее изменение (${undoCount})`)
                }
                variant="ghost"
                disabled={!canUndo}
                onClick={requestUndo}
              />
              {undoCount !== null && undoCount > 0 && (
                <span
                  aria-hidden="true"
                  className={`pointer-events-none absolute inset-0 grid place-items-center text-[8px] leading-none font-semibold text-white/65 tabular-nums ${canUndo ? "" : "opacity-40"}`}
                >
                  {undoCount}
                </span>
              )}
            </div>
            <StudioIconButton
              icon={Trash2}
              label="Удалить выделенные фото"
              variant="ghost"
              disabled={!deletablePhotos.length}
              onClick={requestDelete}
            />
          </div>
        </div>
        <GalleryTabs />
        {itemCount === 0 ? (
          <div className="flex min-h-[88px] flex-1 items-center rounded-tl-lg bg-[#1C1C1E]/90 px-3 text-xs text-white/45 ">
            {folder === "favorites" && "Пока нет лучших фотографий"}
            {folder === "processed" && "Пока нет обработанных фотографий"}
          </div>
        ) : (
          <div
            ref={areaRef}
            className={`group/filmstrip relative flex min-h-[88px] flex-1 overflow-hidden rounded-tl-lg bg-[#1C1C1E]/90 p-2 ${horizontal ? "flex-col justify-center" : "flex-row"}`}
          >
            {pendingImportCount > 0 && (
              <span role="status" className="sr-only">
                Импорт фото…
              </span>
            )}
            <div
              ref={scrollRef}
              role="listbox"
              aria-label="Галерея фотографий"
              aria-multiselectable="true"
              aria-busy={pendingImportCount > 0}
              data-gallery-columns={columns}
              data-gallery-column-step={columnStep}
              tabIndex={0}
              onPointerDown={() => setShowFocusOutline(false)}
              onBlur={() => setShowFocusOutline(true)}
              onKeyDown={(event) => {
                if (
                  ["ArrowLeft", "ArrowRight", "KeyA", "KeyD"].includes(event.code) &&
                  !event.ctrlKey &&
                  !event.metaKey &&
                  !event.altKey
                ) {
                  setShowFocusOutline(false);
                }
                if ((event.ctrlKey || event.metaKey) && event.code === "KeyA" && !event.altKey) {
                  event.preventDefault();
                  selectAllPhotos();
                }
                if (event.key === "Delete" && deletablePhotos.length > 0) {
                  event.preventDefault();
                  requestDelete();
                }
              }}
              className={`min-h-0 min-w-0 [overflow-anchor:none] [scrollbar-width:none] ${horizontal ? "h-[72px] shrink-0 overflow-x-auto overflow-y-hidden" : "flex-1 self-stretch overflow-x-hidden overflow-y-auto"} ${showFocusOutline ? "focus-visible:outline focus-visible:outline-white/40" : "outline-none"}`}
            >
              <div
                ref={rowRef}
                className="relative"
                style={{
                  width: horizontal ? extent : "100%",
                  height: horizontal ? GALLERY_TILE : extent,
                }}
              >
                {virtualIndices.map((index) => {
                  const photo = photos[index];
                  const { x, y } = galleryTilePosition(index, columns, columnStep);
                  if (!photo) {
                    return (
                      <div
                        key={`pending-${index}`}
                        aria-hidden
                        className="filmstrip-photo-surface pointer-events-none absolute top-0 left-0 h-[72px] w-[72px] rounded-lg"
                        style={{ transform: `translate(${x}px, ${y}px)` }}
                      />
                    );
                  }
                  const line = galleryLine(index, columns);
                  const processing = isProcessing && processingPhotoIds.includes(photo.id);
                  const showQueued = isProcessing && (queuedIds?.has(photo.id) ?? false);
                  return (
                    <GalleryCard
                      key={photo.id}
                      photo={photo}
                      projectId={project?.id}
                      x={x}
                      y={y}
                      active={photo.id === activePhotoId}
                      selected={selected.has(photo.id)}
                      processing={processing}
                      queued={
                        !processing &&
                        (showQueued || (isProcessing && !queuedIds && !photo.processedPath))
                      }
                      showQueued={showQueued}
                      preparing={initializing && persistedSelection.has(photo.id)}
                      visible={line >= (range?.startIndex ?? 0) && line <= (range?.endIndex ?? 0)}
                      selectPhoto={selectPhoto}
                    />
                  );
                })}
              </div>
            </div>
            <GalleryScrollIndicator scrollRef={scrollRef} horizontal={horizontal} extent={extent} />
          </div>
        )}
      </div>
    </footer>
  );
});
