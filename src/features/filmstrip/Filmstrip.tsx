import { deleteProjectPhoto } from "@shared/lib/tauri";
import type { PhotoItem } from "@shared/types";
import { StudioConfirmDialog, StudioIconButton, StudioLoadingGradient } from "@shared/ui";
import { useVirtualizer } from "@tanstack/react-virtual";
import { convertFileSrc } from "@tauri-apps/api/core";
import { X } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { usePhotoAreaSelection } from "./usePhotoAreaSelection";

const PHOTO_SIZE = 72;
const ITEM_SIZE = 80;
const ITEM_GAP = 8;

export const Filmstrip: React.FC = () => {
  const [deleting, setDeleting] = useState<PhotoItem | null>(null);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [deleteError, setDeleteError] = useState("");
  const project = useEditorStore((state) => state.project);
  const parentRef = useRef<HTMLDivElement>(null);
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const processingPhotoId = useEditorStore((state) => state.processingPhotoId);
  const selectPhoto = useEditorStore((state) => state.selectPhoto);
  const selectAllPhotos = useEditorStore((state) => state.selectAllPhotos);
  const { area, selected, handlers } = usePhotoAreaSelection(
    parentRef,
    PHOTO_SIZE,
    ITEM_SIZE + ITEM_GAP
  );

  const virtualizer = useVirtualizer({
    horizontal: true,
    count: photos.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => ITEM_SIZE,
    gap: ITEM_GAP,
  });

  useEffect(() => {
    if (!activePhotoId) return;
    const idx = photos.findIndex((p) => p.id === activePhotoId);
    if (idx >= 0) {
      virtualizer.scrollToIndex(idx, { align: "auto" });
    }
  }, [activePhotoId, photos, virtualizer]);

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
    <footer className="flex h-24 w-full shrink-0 items-center border-t border-white/[0.12] bg-[#1C1C1E]/45 px-3 backdrop-blur-2xl backdrop-saturate-180">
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
      {photos.length === 0 ? (
        <div className="flex h-full w-full items-center justify-center text-[12px] text-white/25" />
      ) : (
        <div
          {...handlers}
          role="listbox"
          aria-label="Галерея фотографий"
          aria-multiselectable="true"
          tabIndex={0}
          onKeyDown={(event) => {
            if ((event.ctrlKey || event.metaKey) && event.code === "KeyA" && !event.altKey) {
              event.preventDefault();
              selectAllPhotos();
            }
          }}
          className="relative h-[72px] w-full rounded focus-visible:outline focus-visible:outline-white/40"
        >
          <div ref={parentRef} className="h-full w-full overflow-x-auto overflow-y-hidden">
            <div className="relative h-full" style={{ width: `${virtualizer.getTotalSize()}px` }}>
              {virtualizer.getVirtualItems().map((virtualItem) => {
                const photo = photos[virtualItem.index];
                const isActive = photo.id === activePhotoId;
                const isSelected = selected.has(photo.id);
                const src = photo.thumbnailPath ? convertFileSrc(photo.thumbnailPath) : null;
                const isCurrentProcessing = isProcessing && photo.id === processingPhotoId;
                const isQueued = isProcessing && !photo.processedPath && !isCurrentProcessing;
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
                    className="group absolute top-0 left-0 h-[72px] w-[72px] cursor-pointer overflow-hidden rounded-[6px] border border-white/[0.08] bg-[#2C2C2E]"
                    style={{
                      transform: `translateX(${virtualItem.start}px)`,
                    }}
                  >
                    {src && (
                      <img
                        src={src}
                        alt={photo.name}
                        className={`h-full w-full object-cover transition-[filter,transform] duration-300 ${
                          isCurrentProcessing
                            ? "animate-blur-breathe scale-105"
                            : isQueued
                              ? "scale-105 blur-[3px] brightness-60"
                              : "scale-100 blur-0 brightness-100"
                        }`}
                        draggable={false}
                      />
                    )}
                    <div
                      aria-hidden
                      className={`pointer-events-none absolute inset-0 rounded-[4px] ${
                        isSelected
                          ? "ring-2 ring-inset ring-[#FB9F3A]"
                          : isActive
                            ? "ring-1 ring-inset ring-white/60"
                            : ""
                      }`}
                    />
                    {!isProcessing && (
                      <div
                        className="absolute right-0 top-0 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100"
                        onClick={(event) => event.stopPropagation()}
                      >
                        <StudioIconButton
                          icon={X}
                          label={`Удалить фото ${photo.name}`}
                          disabled={isUpdatingPhotos}
                          onClick={() => {
                            setDeleteError("");
                            setDeleting(photo);
                          }}
                        />
                      </div>
                    )}
                    {isCurrentProcessing && <StudioLoadingGradient />}
                  </div>
                );
              })}
            </div>
          </div>
          {area && (
            <div
              aria-hidden
              className="pointer-events-none absolute z-10 border border-[#FB9F3A] bg-[#FB9F3A]/15"
              style={{
                left: area.left,
                top: area.top,
                width: area.right - area.left,
                height: area.bottom - area.top,
              }}
            />
          )}
        </div>
      )}
    </footer>
  );
};
