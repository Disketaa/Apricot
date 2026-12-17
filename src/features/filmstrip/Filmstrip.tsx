import { deleteProjectPhoto } from "@shared/lib/tauri";
import type { PhotoItem } from "@shared/types";
import { StudioConfirmDialog, StudioIconButton, StudioLoadingGradient } from "@shared/ui";
import { useVirtualizer } from "@tanstack/react-virtual";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Trash2 } from "lucide-react";
import React, { useEffect, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { FilmstripThumbnail } from "./FilmstripThumbnail";
import {
  FILMSTRIP_PHOTO_GAP,
  FILMSTRIP_PHOTO_SIZE,
  usePhotoSelectionGallery,
} from "./PhotoSelectionSurface";

export const Filmstrip: React.FC = () => {
  const [deleting, setDeleting] = useState<PhotoItem | null>(null);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [deleteError, setDeleteError] = useState("");
  const project = useEditorStore((state) => state.project);
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const pendingImportCount = useEditorStore((state) => state.pendingImportCount);
  const processingPhotoId = useEditorStore((state) => state.processingPhotoId);
  const queuedPhotoIds = useEditorStore((state) => state.queuedPhotoIds);
  const selectPhoto = useEditorStore((state) => state.selectPhoto);
  const selectAllPhotos = useEditorStore((state) => state.selectAllPhotos);
  const selectPhotoArea = useEditorStore((state) => state.selectPhotoArea);
  const { footerRef, scrollRef, rowRef, previewSelection } = usePhotoSelectionGallery();
  const selected = previewSelection ?? new Set(selectedIds);
  const activePhoto = photos.find((photo) => photo.id === activePhotoId);
  const deletablePhoto = isProcessing || isUpdatingPhotos ? undefined : activePhoto;
  const itemCount = photos.length + pendingImportCount;

  const virtualizer = useVirtualizer({
    horizontal: true,
    count: itemCount,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => FILMSTRIP_PHOTO_SIZE,
    gap: FILMSTRIP_PHOTO_GAP,
  });

  useEffect(() => {
    if (!activePhotoId) return;
    const idx = photos.findIndex((p) => p.id === activePhotoId);
    if (idx >= 0) {
      virtualizer.scrollToIndex(idx, { align: "auto" });
    }
  }, [activePhotoId, photos, virtualizer]);

  useEffect(() => {
    if (pendingImportCount > 0) virtualizer.scrollToIndex(photos.length, { align: "auto" });
  }, [pendingImportCount, photos.length, virtualizer]);

  useEffect(() => {
    const footer = footerRef.current;
    if (!footer) return;
    const scrollOnWheel = (event: WheelEvent) => {
      const scroller = scrollRef.current;
      if (!scroller || scroller.scrollWidth <= scroller.clientWidth) return;
      if (
        event.ctrlKey ||
        event.metaKey ||
        Math.abs(event.deltaY) <= Math.abs(event.deltaX) ||
        (event.target as Element).closest("dialog")
      )
        return;
      event.preventDefault();
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? scroller.clientWidth : 1;
      scroller.scrollLeft += event.deltaY * unit;
    };
    footer.addEventListener("wheel", scrollOnWheel, { passive: false });
    return () => footer.removeEventListener("wheel", scrollOnWheel);
  }, [footerRef, scrollRef]);

  const requestDelete = (photo: PhotoItem) => {
    setDeleteError("");
    setDeleting(photo);
  };

  const confirmDelete = async () => {
    const { beginPhotoUpdate, finishPhotoUpdate, syncProjectPhotos } = useEditorStore.getState();
    if (!project || !deleting || deleteBusy || !beginPhotoUpdate()) return;
    setDeleteBusy(true);
    setDeleteError("");
    try {
      syncProjectPhotos(await deleteProjectPhoto(project.id, deleting.id));
      setDeleting(null);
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
          target.closest('[role="option"], button, dialog')
        )
          return;
        const scroll = scrollRef.current;
        if (
          scroll?.contains(target) &&
          event.clientY >= scroll.getBoundingClientRect().top + scroll.clientHeight
        )
          return;
        selectPhotoArea([], false);
      }}
      className="flex h-24 w-full shrink-0 items-center gap-3 border-t border-white/[0.12] bg-[#1C1C1E]/45 px-3 backdrop-blur-2xl backdrop-saturate-180"
    >
      {deleting && (
        <StudioConfirmDialog
          title="Удалить фотографию?"
          description={`Фото «${deleting.name}», его исходник и все обработанные версии будут удалены из проекта с диска без возможности восстановления. Оригинальный файл, выбранный при импорте, останется на месте.`}
          busy={deleteBusy}
          error={deleteError}
          onCancel={() => setDeleting(null)}
          onConfirm={() => void confirmDelete()}
        />
      )}
      {pendingImportCount > 0 && (
        <span role="status" className="sr-only">
          Импорт фото…
        </span>
      )}
      {itemCount === 0 ? (
        <div className="flex h-full w-full items-center justify-center text-[12px] text-white/25" />
      ) : (
        <>
          <div
            ref={scrollRef}
            role="listbox"
            aria-label="Галерея фотографий"
            aria-multiselectable="true"
            aria-busy={pendingImportCount > 0}
            tabIndex={0}
            onKeyDown={(event) => {
              if ((event.ctrlKey || event.metaKey) && event.code === "KeyA" && !event.altKey) {
                event.preventDefault();
                selectAllPhotos();
              }
              if (event.key === "Delete" && deletablePhoto) {
                event.preventDefault();
                requestDelete(deletablePhoto);
              }
            }}
            className="h-full min-w-0 flex-1 overflow-x-auto overflow-y-hidden rounded focus-visible:outline focus-visible:outline-white/40"
          >
            <div
              ref={rowRef}
              className="relative top-3 h-[72px]"
              style={{ width: `${virtualizer.getTotalSize()}px` }}
            >
              {virtualizer.getVirtualItems().map((virtualItem) => {
                const photo = photos[virtualItem.index];
                const position = { transform: `translateX(${virtualItem.start}px)` };
                if (!photo) {
                  return (
                    <div
                      key={`pending-${virtualItem.index}`}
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
                const isCurrentProcessing = isProcessing && photo.id === processingPhotoId;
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
                    title={photo.name}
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
                    {isCurrentProcessing && <StudioLoadingGradient />}
                  </div>
                );
              })}
            </div>
          </div>
          <div className="shrink-0">
            <StudioIconButton
              icon={Trash2}
              label={activePhoto ? `Удалить фото ${activePhoto.name}` : "Удалить фото"}
              variant="ghost"
              disabled={!deletablePhoto}
              onClick={() => {
                if (deletablePhoto) requestDelete(deletablePhoto);
              }}
            />
          </div>
        </>
      )}
    </footer>
  );
};
