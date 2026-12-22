import { setProjectPhotosLiked } from "@shared/lib/tauri";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import type { PhotoItem } from "@shared/types";
import { StudioIconButton } from "@shared/ui";
import { Heart } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";

import { isPhotoLocked, useEditorStore } from "@/store/useEditorStore";

function favoriteTargets(photos: PhotoItem[], activeId: string | null, selectedIds: string[]) {
  const ids = new Set(selectedIds.length > 1 ? selectedIds : activeId ? [activeId] : selectedIds);
  return photos.filter((photo) => ids.has(photo.id));
}

export function PhotoFavoriteAction() {
  const control = useRef<HTMLDivElement>(null);
  const [error, setError] = useState("");
  const operation = useRef(0);
  const latestOperations = useRef(new Map<string, number>());
  const confirmedLikes = useRef(new Map<string, boolean>());
  const persistence = useRef<Promise<void>>(Promise.resolve());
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
  const applyLikes = useCallback((projectId: string, likes: ReadonlyMap<string, boolean>) => {
    const state = useEditorStore.getState();
    const project = state.project;
    if (project?.id !== projectId || !likes.size) return;
    const nextPhotos = state.photos.map((photo) => {
      if (!likes.has(photo.id)) return photo;
      const value = likes.get(photo.id) === true;
      return Boolean(photo.liked) === value ? photo : { ...photo, liked: value };
    });
    if (nextPhotos.every((photo, index) => photo === state.photos[index])) return;
    state.syncProjectPhotos({ ...project, photos: nextPhotos }, false, [...likes.keys()]);
  }, []);

  const toggle = useCallback(async () => {
    const state = useEditorStore.getState();
    const project = state.project;
    if (!project || state.isUpdatingPhotos) return;
    const targetPhotos = favoriteTargets(
      state.photos,
      state.activePhotoId,
      state.selectedPhotoIds
    ).filter((photo) => !isPhotoLocked(state, photo.id));
    const nextLiked = !targetPhotos.every((photo) => photo.liked);
    const ids = targetPhotos
      .filter((photo) => Boolean(photo.liked) !== nextLiked)
      .map((photo) => photo.id);
    if (!ids.length) return;

    const key = (id: string) => `${project.id}\0${id}`;
    const previousLikes = new Map(
      targetPhotos.map((photo) => [photo.id, Boolean(photo.liked)] as const)
    );
    for (const id of ids) {
      if (!confirmedLikes.current.has(key(id))) {
        confirmedLikes.current.set(key(id), previousLikes.get(id) ?? false);
      }
    }
    operation.current += 1;
    const operationId = operation.current;
    for (const id of ids) latestOperations.current.set(key(id), operationId);

    applyLikes(project.id, new Map(ids.map((id) => [id, nextLiked] as const)));
    setError("");

    const run = async () => {
      const isLatest = (idsToCheck: string[]) =>
        idsToCheck.some((id) => latestOperations.current.get(key(id)) === operationId);
      const rollback = (idsToCheck: string[]) => {
        const rollbackIds = idsToCheck.filter(
          (id) => latestOperations.current.get(key(id)) === operationId
        );
        if (!rollbackIds.length) return;
        applyLikes(
          project.id,
          new Map(
            rollbackIds.map(
              (id) =>
                [
                  id,
                  confirmedLikes.current.get(key(id)) ??
                    previousLikes.get(id) ??
                    !nextLiked,
                ] as const
            )
          )
        );
      };
      try {
        const result = await setProjectPhotosLiked(project.id, ids, nextLiked);
        const resultPhotos = new Map(
          result.project.photos.map((photo) => [photo.id, photo] as const)
        );
        for (const id of ids) {
          const photo = resultPhotos.get(id);
          if (photo) confirmedLikes.current.set(key(id), Boolean(photo.liked));
        }
        const failedIds = ids.filter((id) => {
          const photo = resultPhotos.get(id);
          return !photo || Boolean(photo.liked) !== nextLiked;
        });
        rollback(failedIds);
        if (result.failures.length && isLatest(ids)) {
          setError(result.failures.join("\n") || "Не удалось сохранить лайк");
        }
      } catch (failure) {
        rollback(ids);
        if (isLatest(ids)) setError(String(failure));
      }
    };
    persistence.current = persistence.current.then(run, run);
    await persistence.current;
  }, [applyLikes]);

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
