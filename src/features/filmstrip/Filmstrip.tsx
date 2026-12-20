import {
  PhotoFavoriteAction,
  PhotoFavoriteIndicator,
} from "@features/photo-favorites/PhotoFavorites";
import { galleryPhotos } from "@features/photo-favorites/photoFavoritesModel";
import { ProjectApplyAction, WORKER_ANIMALS } from "@features/project-macros/ProjectApplyAction";
import { deleteProjectPhoto, restoreProjectPhoto } from "@shared/lib/tauri";
import type { PhotoItem } from "@shared/types";
import { StudioConfirmDialog, StudioIconButton, StudioLoadingGradient } from "@shared/ui";
import { useVirtualizer } from "@tanstack/react-virtual";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Images, RotateCcw, Trash2 } from "lucide-react";
import React, { useEffect, useMemo, useRef, useState } from "react";

import { isPhotoLocked, useEditorStore } from "@/store/useEditorStore";

import { FilmstripThumbnail } from "./FilmstripThumbnail";
import { GalleryTabs } from "./GalleryTabs";
import {
  FILMSTRIP_PHOTO_GAP,
  FILMSTRIP_PHOTO_SIZE,
  usePhotoSelectionGallery,
} from "./PhotoSelectionSurface";
import { ProcessedIndicator } from "./ProcessedIndicator";

function WorkerAnimalBadge({ worker }: { worker: number }) {
  const animal = WORKER_ANIMALS[worker] ?? WORKER_ANIMALS[0];
  const Icon = animal.icon;
  return (
    <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center">
      <span className="worker-animal-badge flex h-9 w-9 items-center justify-center rounded-2xl border border-white/[0.16] bg-[#1C1C1E]/45 shadow-[0_4px_12px_rgba(0,0,0,0.18),inset_0_1px_0_rgba(255,255,255,0.1)] backdrop-blur-xl backdrop-saturate-150">
        <Icon size={18} strokeWidth={1.5} color={animal.color} aria-hidden="true" />
      </span>
    </div>
  );
}

export const Filmstrip: React.FC = () => {
  const [deleting, setDeleting] = useState<PhotoItem[] | null>(null);
  const [restoring, setRestoring] = useState<PhotoItem[] | null>(null);
  const [galleryWidth, setGalleryWidth] = useState(0);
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
    state.galleryFolder === "all" ? state.pendingImportCount : 0
  );
  const processingPhotoIds = useEditorStore((state) => state.processingPhotoIds);
  const queuedPhotoIds = useEditorStore((state) => state.queuedPhotoIds);
  const selectPhoto = useEditorStore((state) => state.selectPhoto);
  const selectAllPhotos = useEditorStore((state) => state.selectAllPhotos);
  const selectPhotoArea = useEditorStore((state) => state.selectPhotoArea);
  const { footerRef, scrollRef, rowRef, previewSelection } = usePhotoSelectionGallery();
  const selected = previewSelection ?? new Set(selectedIds);
  const canEdit = (photo: PhotoItem) =>
    !isUpdatingPhotos &&
    !isPhotoLocked({ isProcessing, processingPhotoIds, queuedPhotoIds }, photo.id);
  const deletablePhotos = photos.filter(
    (photo) => selectedIds.includes(photo.id) && canEdit(photo)
  );
  const restorablePhotos = deletablePhotos.filter((photo) => photo.processedPath);
  const activeIndex = photos.findIndex((photo) => photo.id === activePhotoId);
  const itemCount = photos.length + pendingImportCount;

  const columns = Math.max(
    1,
    Math.floor((galleryWidth + FILMSTRIP_PHOTO_GAP) / (FILMSTRIP_PHOTO_SIZE + FILMSTRIP_PHOTO_GAP))
  );
  const virtualizer = useVirtualizer({
    count: Math.ceil(itemCount / columns),
    getScrollElement: () => scrollRef.current,
    estimateSize: () => FILMSTRIP_PHOTO_SIZE,
    gap: FILMSTRIP_PHOTO_GAP,
    paddingStart: 12,
    paddingEnd: 12,
  });

  useEffect(() => {
    const scroll = scrollRef.current;
    if (!scroll) return;
    const update = () => setGalleryWidth(scroll.clientWidth);
    update();
    const observer = new ResizeObserver(update);
    observer.observe(scroll);
    return () => observer.disconnect();
  }, [scrollRef, itemCount > 0]);

  const selectionKey = selectedIds.join("|");
  useEffect(() => {
    if (previousSelection.current !== null && previousSelection.current !== selectionKey) {
      setSelectionFlash((value) => value + 1);
    }
    previousSelection.current = selectionKey;
  }, [selectionKey]);

  useEffect(() => {
    if (!activePhotoId) return;
    const idx = photos.findIndex((p) => p.id === activePhotoId);
    if (idx >= 0) {
      virtualizer.scrollToIndex(Math.floor(idx / columns), { align: "auto" });
    }
  }, [activePhotoId, photos, virtualizer, columns]);

  useEffect(() => {
    if (pendingImportCount > 0)
      virtualizer.scrollToIndex(Math.floor(photos.length / columns), { align: "auto" });
  }, [pendingImportCount, photos.length, virtualizer, columns]);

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

  const requestRestore = () => {
    if (!restorablePhotos.length) return;
    setDeleteError("");
    setRestoring(restorablePhotos);
  };

  const confirmRestore = async () => {
    const { beginPhotoUpdate, finishPhotoUpdate, syncProjectPhotos } = useEditorStore.getState();
    if (!project || !restoring || deleteBusy || !beginPhotoUpdate(restoring.map(({ id }) => id)))
      return;
    setDeleteBusy(true);
    setDeleteError("");
    try {
      for (const photo of restoring) {
        syncProjectPhotos(await restoreProjectPhoto(project.id, photo.id), false, [photo.id]);
        setRestoring((remaining) => remaining?.filter((item) => item.id !== photo.id) ?? null);
      }
      setRestoring(null);
    } catch (error) {
      setDeleteError(String(error));
    } finally {
      finishPhotoUpdate();
      setDeleteBusy(false);
    }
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
      className="relative flex h-full w-full shrink-0 flex-col border-t border-white/[0.12]"
    >
      <div
        aria-hidden
        className="pointer-events-none absolute inset-0 bg-[#1C1C1E]/45 backdrop-blur-2xl backdrop-saturate-180"
      />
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
      {restoring && (
        <StudioConfirmDialog
          title={restoring.length === 1 ? "Вернуть исходное фото?" : "Вернуть исходные фото?"}
          confirmLabel="Вернуть"
          busyLabel="Возвращение..."
          description={
            restoring.length === 1
              ? `Фото «${restoring[0].name}» вернётся к исходному виду. Его обработанные файлы будут удалены с диска.`
              : `Фото вернутся к исходному виду: ${restoring.length}. Их обработанные файлы будут удалены с диска.`
          }
          busy={deleteBusy}
          error={deleteError}
          onCancel={() => setRestoring(null)}
          onConfirm={() => void confirmRestore()}
        />
      )}
      <div
        data-gallery-actions
        className="absolute bottom-full left-1/2 mb-3 flex h-12 max-w-[calc(100%-24px)] -translate-x-1/2 items-center gap-4 rounded-xl border border-white/[0.12] bg-[#1C1C1E]/55 px-3 shadow-xl backdrop-blur-2xl backdrop-saturate-180"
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
          <StudioIconButton
            icon={RotateCcw}
            label="Вернуть исходное фото"
            variant="ghost"
            disabled={!restorablePhotos.length}
            onClick={requestRestore}
          />
          <StudioIconButton
            icon={Trash2}
            label="Удалить выделенные фото"
            variant="ghost"
            disabled={!deletablePhotos.length}
            onClick={requestDelete}
          />
        </div>
      </div>
      <div className="relative flex min-h-0 w-full flex-1 flex-col px-3">
        <GalleryTabs />
        <div className="flex min-h-0 flex-1 items-stretch gap-3 rounded-tr-lg bg-[#2C2C2E] pt-2">
          {pendingImportCount > 0 && (
            <span role="status" className="sr-only">
              Импорт фото…
            </span>
          )}
          {itemCount === 0 ? (
            <div className="flex min-w-0 flex-1 items-center px-3 text-xs text-white/45">
              {folder === "favorites" && "Пока нет лучших фотографий"}
              {folder === "processed" && "Пока нет обработанных фотографий"}
            </div>
          ) : (
            <>
              <div
                ref={scrollRef}
                role="listbox"
                aria-label="Галерея фотографий"
                aria-multiselectable="true"
                aria-busy={pendingImportCount > 0}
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
                className={`min-w-0 flex-1 overflow-x-hidden overflow-y-auto rounded ${showFocusOutline ? "focus-visible:outline focus-visible:outline-white/40" : "outline-none"}`}
              >
                <div
                  key={folder}
                  ref={rowRef}
                  className="gallery-folder-content relative w-full"
                  style={{ height: `${virtualizer.getTotalSize()}px` }}
                >
                  {virtualizer.getVirtualItems().flatMap((virtualItem) =>
                    Array.from({ length: columns }, (_, column) => {
                      const index = virtualItem.index * columns + column;
                      if (index >= itemCount) return null;
                      const photo = photos[index];
                      const position = {
                        transform: `translate(${column * (FILMSTRIP_PHOTO_SIZE + FILMSTRIP_PHOTO_GAP)}px, ${virtualItem.start}px)`,
                      };
                      if (!photo) {
                        return (
                          <div
                            key={`pending-${index}`}
                            aria-hidden
                            className="pointer-events-none absolute top-0 left-0 h-[72px] w-[72px] overflow-hidden rounded-lg bg-[#2C2C2E]"
                            style={position}
                          >
                            <StudioLoadingGradient bandClassName="w-[140%] via-white/[0.12]" />
                          </div>
                        );
                      }
                      const isActive = photo.id === activePhotoId;
                      const isSelected = selected.has(photo.id);
                      const src = photo.thumbnailPath ? convertFileSrc(photo.thumbnailPath) : null;
                      const isCurrentProcessing =
                        isProcessing && processingPhotoIds.includes(photo.id);
                      const isQueued =
                        isProcessing &&
                        !isCurrentProcessing &&
                        (queuedPhotoIds?.includes(photo.id) ?? !photo.processedPath);
                      return (
                        <div
                          key={photo.id}
                          role="option"
                          aria-selected={isSelected}
                          aria-current={isActive ? "true" : undefined}
                          onClick={(event) =>
                            selectPhoto(
                              photo.id,
                              event.shiftKey
                                ? "range"
                                : event.ctrlKey || event.metaKey
                                  ? "toggle"
                                  : "single"
                            )
                          }
                          title={`${photo.name}${photo.processedPath ? " — обработано" : ""}${photo.liked ? " — понравилось" : ""}`}
                          className="group absolute top-0 left-0 h-[72px] w-[72px] cursor-pointer overflow-hidden rounded-lg bg-[#2C2C2E]"
                          style={position}
                        >
                          {src && (
                            <FilmstripThumbnail
                              key={src}
                              src={src}
                              alt={photo.name}
                              processing={isCurrentProcessing}
                              queued={isQueued}
                            />
                          )}
                          <div
                            aria-hidden
                            className={`pointer-events-none absolute inset-0 rounded-lg ring-inset transition-[box-shadow,background-color] duration-[240ms] ease-out motion-reduce:transition-none ${
                              isActive && isSelected
                                ? "ring-2 ring-[#FFBA68] group-hover:ring-[3px]"
                                : isActive
                                  ? "ring-2 ring-white/60 group-hover:ring-[3px] group-hover:ring-white/80"
                                  : isSelected
                                    ? "ring-2 ring-[#FB9F3A] group-hover:ring-[#FFBA68]"
                                    : "ring-1 ring-white/[0.08] group-hover:ring-white/30"
                            }`}
                          />
                          {photo.processedPath && !isCurrentProcessing && !isQueued && (
                            <ProcessedIndicator />
                          )}
                          {isCurrentProcessing && <StudioLoadingGradient />}
                          {isCurrentProcessing && (
                            <WorkerAnimalBadge
                              worker={Math.max(0, processingPhotoIds.indexOf(photo.id))}
                            />
                          )}
                          <PhotoFavoriteIndicator liked={Boolean(photo.liked)} />
                        </div>
                      );
                    })
                  )}
                </div>
              </div>
            </>
          )}
        </div>
      </div>
    </footer>
  );
};
