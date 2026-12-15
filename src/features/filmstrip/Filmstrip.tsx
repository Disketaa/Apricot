import { deleteProjectPhoto } from "@shared/lib/tauri";
import type { PhotoItem } from "@shared/types";
import { StudioConfirmDialog, StudioIconButton } from "@shared/ui";
import { useVirtualizer } from "@tanstack/react-virtual";
import { convertFileSrc } from "@tauri-apps/api/core";
import { X } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

export const Filmstrip: React.FC = () => {
  const [deleting, setDeleting] = useState<PhotoItem | null>(null);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [deleteError, setDeleteError] = useState("");
  const project = useEditorStore((state) => state.project);
  const parentRef = useRef<HTMLDivElement>(null);
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const processingPhotoId = useEditorStore((state) => state.processingPhotoId);
  const setActivePhotoId = useEditorStore((state) => state.setActivePhotoId);

  const virtualizer = useVirtualizer({
    horizontal: true,
    count: photos.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => 80,
    gap: 8,
  });

  useEffect(() => {
    if (!activePhotoId) return;
    const idx = photos.findIndex((p) => p.id === activePhotoId);
    if (idx >= 0) {
      virtualizer.scrollToIndex(idx, { align: "auto" });
    }
  }, [activePhotoId, photos, virtualizer]);

  const confirmDelete = async () => {
    if (!project || !deleting || deleteBusy || useEditorStore.getState().isProcessing) return;
    setDeleteBusy(true);
    setDeleteError("");
    try {
      const updated = await deleteProjectPhoto(project.id, deleting.id);
      useEditorStore.setState((state) => {
        if (state.project?.id !== project.id) return state;
        const deletedIndex = state.photos.findIndex((photo) => photo.id === deleting.id);
        const nextId =
          state.activePhotoId === deleting.id
            ? (updated.photos[Math.min(deletedIndex, updated.photos.length - 1)]?.id ?? null)
            : state.activePhotoId;
        return { project: updated, photos: updated.photos, activePhotoId: nextId };
      });
      setDeleting(null);
    } catch (error) {
      setDeleteError(String(error));
    } finally {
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
        <div ref={parentRef} className="h-[72px] w-full overflow-x-auto overflow-y-hidden">
          <div className="relative h-full" style={{ width: `${virtualizer.getTotalSize()}px` }}>
            {virtualizer.getVirtualItems().map((virtualItem) => {
              const photo = photos[virtualItem.index];
              const isActive = photo.id === activePhotoId;
              const src = convertFileSrc(photo.thumbnailPath ?? photo.path);
              const isCurrentProcessing = isProcessing && photo.id === processingPhotoId;
              const isQueued = isProcessing && !photo.processedPath && !isCurrentProcessing;
              return (
                <div
                  key={photo.id}
                  onClick={() => setActivePhotoId(photo.id)}
                  title={photo.name}
                  className={`group absolute top-0 left-0 h-[72px] w-[72px] cursor-pointer overflow-hidden rounded-[6px] border bg-[#2C2C2E] ${
                    isActive ? "border-[#0A84FF]" : "border-white/[0.08]"
                  }`}
                  style={{
                    transform: `translateX(${virtualItem.start}px)`,
                  }}
                >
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
                  {!isProcessing && (
                    <div
                      className="absolute right-0 top-0 opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100"
                      onClick={(event) => event.stopPropagation()}
                    >
                      <StudioIconButton
                        icon={X}
                        label={`Удалить фото ${photo.name}`}
                        onClick={() => {
                          setDeleteError("");
                          setDeleting(photo);
                        }}
                      />
                    </div>
                  )}
                  {isCurrentProcessing && (
                    <div className="pointer-events-none absolute inset-0 overflow-hidden">
                      <div className="animate-shimmer-pingpong absolute inset-y-0 w-[140%] bg-gradient-to-r from-transparent via-white/[0.22] to-transparent" />
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}
    </footer>
  );
};
