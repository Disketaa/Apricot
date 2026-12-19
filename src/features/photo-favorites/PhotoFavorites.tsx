import { setProjectPhotosLiked } from "@shared/lib/tauri";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import type { PhotoItem } from "@shared/types";
import { StudioIconButton } from "@shared/ui";
import { Folder, FolderHeart, Heart } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";

import { isPhotoLocked, useEditorStore } from "@/store/useEditorStore";

function favoriteTargets(photos: PhotoItem[], activeId: string | null, selectedIds: string[]) {
  const ids = new Set(selectedIds.length > 1 ? selectedIds : activeId ? [activeId] : selectedIds);
  return photos.filter((photo) => ids.has(photo.id));
}

export function GalleryFolders() {
  const folder = useEditorStore((state) => state.galleryFolder);
  const setFolder = useEditorStore((state) => state.setGalleryFolder);
  const photos = useEditorStore((state) => state.photos);
  const favoriteCount = useMemo(() => photos.filter((photo) => photo.liked).length, [photos]);

  return (
    <div
      role="group"
      aria-label="Папки галереи"
      className="flex shrink-0 flex-col gap-1 self-stretch justify-center border-r border-white/10 pr-3"
    >
      <StudioIconButton
        icon={Folder}
        label="Все фотографии"
        variant="ghost"
        pressed={folder === "all"}
        onClick={() => setFolder("all")}
      />
      <div className="relative">
        <StudioIconButton
          icon={FolderHeart}
          label={`Понравившиеся (${favoriteCount})`}
          variant="ghost"
          pressed={folder === "favorites"}
          accent={folder === "favorites" ? "rose" : undefined}
          onClick={() => setFolder("favorites")}
        />
        <span
          aria-hidden="true"
          style={studioAccentStyle("rose")}
          className={`pointer-events-none absolute right-0 bottom-0 rounded px-1 text-[8px] leading-3 tabular-nums text-[var(--studio-accent)] bg-black/80 transition-opacity duration-200 motion-reduce:transition-none ${favoriteCount ? "opacity-100" : "opacity-0"}`}
        >
          {favoriteCount}
        </span>
      </div>
    </div>
  );
}

export function PhotoFavoriteAction() {
  const control = useRef<HTMLDivElement>(null);
  const [error, setError] = useState("");
  const {
    photos,
    activePhotoId,
    selectedPhotoIds,
    isProcessing,
    processingPhotoIds,
    queuedPhotoIds,
    isUpdatingPhotos,
  } = useEditorStore(
    useShallow((state) => ({
      photos: state.photos,
      activePhotoId: state.activePhotoId,
      selectedPhotoIds: state.selectedPhotoIds,
      isProcessing: state.isProcessing,
      processingPhotoIds: state.processingPhotoIds,
      queuedPhotoIds: state.queuedPhotoIds,
      isUpdatingPhotos: state.isUpdatingPhotos,
    }))
  );
  const targets = useMemo(
    () =>
      favoriteTargets(photos, activePhotoId, selectedPhotoIds).filter(
        (photo) => !isPhotoLocked({ isProcessing, processingPhotoIds, queuedPhotoIds }, photo.id)
      ),
    [photos, activePhotoId, selectedPhotoIds, isProcessing, processingPhotoIds, queuedPhotoIds]
  );
  const liked = targets.length > 0 && targets.every((photo) => photo.liked);
  const toggle = useCallback(async () => {
    const state = useEditorStore.getState();
    const targetPhotos = favoriteTargets(
      state.photos,
      state.activePhotoId,
      state.selectedPhotoIds
    ).filter((photo) => !isPhotoLocked(state, photo.id));
    const nextLiked = !targetPhotos.every((photo) => photo.liked);
    const ids = targetPhotos
      .filter((photo) => Boolean(photo.liked) !== nextLiked)
      .map((photo) => photo.id);
    if (!state.project || !ids.length || !state.beginPhotoUpdate(ids)) return;
    setError("");
    try {
      const result = await setProjectPhotosLiked(state.project.id, ids, nextLiked);
      state.syncProjectPhotos(result.project, false, ids);
      if (result.failures.length) setError(result.failures.join("\n"));
    } catch (failure) {
      setError(String(failure));
    } finally {
      state.finishPhotoUpdate();
    }
  }, []);

  useEffect(() => {
    function handleKeyDown(event: KeyboardEvent) {
      if (event.code !== "ArrowUp" && event.code !== "KeyF") return;
      if (
        event.defaultPrevented ||
        event.isComposing ||
        event.altKey ||
        event.ctrlKey ||
        event.metaKey ||
        event.shiftKey ||
        !control.current ||
        control.current.closest("[inert]") ||
        document.querySelector("dialog[open]")
      )
        return;
      if (
        event.target instanceof Element &&
        event.target.closest(
          'input, textarea, select, [contenteditable]:not([contenteditable="false"]), [role="separator"], [role="slider"]'
        )
      )
        return;
      event.preventDefault();
      if (!event.repeat) void toggle();
    }
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [toggle]);

  return (
    <div ref={control} className="relative">
      <StudioIconButton
        icon={Heart}
        label={`${liked ? "Убрать из понравившихся" : "Добавить в понравившиеся"}${targets.length > 1 ? ` · ${targets.length} фото` : ""} (↑ / F)`}
        variant="ghost"
        pressed={liked}
        accent={liked ? "rose" : undefined}
        iconFilled={liked}
        disabled={!targets.length || isUpdatingPhotos}
        onClick={() => void toggle()}
      />
      {error && (
        <span role="alert" className="gallery-favorite-error">
          Не удалось сохранить изменения для некоторых фото. {error}
        </span>
      )}
    </div>
  );
}

export function PhotoFavoriteIndicator({ liked }: { liked: boolean }) {
  return (
    <span
      aria-hidden="true"
      data-liked={liked}
      style={studioAccentStyle("rose")}
      className="gallery-favorite-indicator pointer-events-none absolute top-1 right-1 z-10 flex size-5 items-center justify-center rounded-full bg-black/70 text-[var(--studio-accent)]"
    >
      <Heart size={12} strokeWidth={1.5} fill="currentColor" />
    </span>
  );
}

export function PhotoFavoriteBackground({ liked }: { liked: boolean }) {
  return (
    <div
      aria-hidden="true"
      data-liked={liked}
      style={studioAccentStyle("rose")}
      className="gallery-favorite-background pointer-events-none absolute inset-0"
    />
  );
}
