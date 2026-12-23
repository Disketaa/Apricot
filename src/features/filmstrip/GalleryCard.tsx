import { PhotoFavoriteIndicator } from "@features/photo-favorites/PhotoFavorites";
import type { PhotoItem } from "@shared/types";
import { convertFileSrc } from "@tauri-apps/api/core";
import { memo } from "react";

import { FilmstripThumbnail } from "./FilmstripThumbnail";
import { ActiveProcessedIndicator, ProcessedIndicator } from "./ProcessedIndicator";

type SelectionMode = "single" | "toggle" | "range";

export const GalleryCard = memo(function GalleryCard({
  photo,
  projectId,
  x,
  y,
  active,
  selected,
  processing,
  queued,
  showQueued,
  preparing,
  visible,
  selectPhoto,
}: {
  photo: PhotoItem;
  projectId: string | undefined;
  x: number;
  y: number;
  active: boolean;
  selected: boolean;
  processing: boolean;
  queued: boolean;
  showQueued: boolean;
  preparing: boolean;
  visible: boolean;
  selectPhoto: (id: string, mode: SelectionMode) => void;
}) {
  const src = photo.thumbnailPath ? convertFileSrc(photo.thumbnailPath) : null;

  return (
    <div
      role="option"
      aria-selected={selected}
      aria-current={active ? "true" : undefined}
      onClick={(event) =>
        selectPhoto(
          photo.id,
          event.shiftKey ? "range" : event.ctrlKey || event.metaKey ? "toggle" : "single"
        )
      }
      title={`${photo.name}${photo.processedPath ? " - обработано" : ""}${photo.liked ? " - избранное" : ""}`}
      data-processing={processing || undefined}
      className="filmstrip-photo-surface group absolute top-0 left-0 h-[72px] w-[72px] cursor-pointer overflow-hidden rounded-lg [contain:paint]"
      style={{ transform: `translate(${x}px, ${y}px)` }}
    >
      {projectId && (src || photo.processedPath) && (
        <FilmstripThumbnail
          key={JSON.stringify([projectId, photo.processedPath ?? src])}
          src={src}
          projectId={projectId}
          photoId={photo.id}
          processedPath={photo.processedPath}
          alt={photo.name}
          priority={active ? 2 : visible ? 1 : 0}
        />
      )}
      {(processing || queued) && (
        <div aria-hidden="true" className="pointer-events-none absolute inset-0 bg-black/35" />
      )}
      <div
        aria-hidden="true"
        className={`pointer-events-none absolute inset-0 rounded-lg border ${
          active && selected
            ? "border-2 border-[#FFBA68]"
            : active
              ? "border-2 border-white/60 group-hover:border-white/80"
              : selected
                ? "border-2 border-[#FB9F3A] group-hover:border-[#FFBA68]"
                : "border-white/[0.08] group-hover:border-white/30"
        }`}
      />
      {processing ? (
        <ActiveProcessedIndicator photo={photo} />
      ) : (
        <ProcessedIndicator
          photo={photo}
          view={
            showQueued
              ? { stage: "queued" }
              : photo.processedPath
                ? { stage: "completed" }
                : preparing
                  ? { stage: "preparing" }
                  : null
          }
        />
      )}
      {photo.liked && <PhotoFavoriteIndicator liked />}
    </div>
  );
});
