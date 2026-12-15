import { useVirtualizer } from "@tanstack/react-virtual";
import { convertFileSrc } from "@tauri-apps/api/core";
import React, { useRef } from "react";

import { useEditorStore } from "@/store/useEditorStore";

export const Filmstrip: React.FC = () => {
  const parentRef = useRef<HTMLDivElement>(null);
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const setActivePhotoId = useEditorStore((state) => state.setActivePhotoId);

  const virtualizer = useVirtualizer({
    horizontal: true,
    count: photos.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => 80,
    gap: 8,
  });

  return (
    <footer className="flex h-24 w-full shrink-0 items-center border-t border-white/[0.08] bg-[#1C1C1E] px-3">
      {photos.length === 0 ? (
        <div className="flex h-full w-full items-center justify-center text-[12px] text-white/40">
          Нет загруженных снимков
        </div>
      ) : (
        <div ref={parentRef} className="h-[72px] w-full overflow-x-auto overflow-y-hidden">
          <div
            className="relative h-full"
            style={{ width: `${virtualizer.getTotalSize()}px` }}
          >
            {virtualizer.getVirtualItems().map((virtualItem) => {
              const photo = photos[virtualItem.index];
              const isActive = photo.id === activePhotoId;
              const src = convertFileSrc(photo.thumbnailPath ?? photo.path);
              return (
                <div
                  key={photo.id}
                  onClick={() => setActivePhotoId(photo.id)}
                  title={photo.name}
                  className={`absolute top-0 left-0 h-[72px] w-[72px] cursor-pointer overflow-hidden rounded-[6px] border bg-[#2C2C2E] ${
                    isActive ? "border-[#0A84FF]" : "border-white/[0.08]"
                  }`}
                  style={{
                    transform: `translateX(${virtualItem.start}px)`,
                  }}
                >
                  <img
                    src={src}
                    alt={photo.name}
                    className="h-full w-full object-cover"
                    draggable={false}
                  />
                </div>
              );
            })}
          </div>
        </div>
      )}
    </footer>
  );
};
