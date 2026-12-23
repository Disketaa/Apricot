import { galleryPhotos } from "@features/photo-favorites/photoFavoritesModel";
import type { PhotoItem, ViewMode } from "@shared/types";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  memo,
  type PointerEvent,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { ViewportImageCache } from "./viewportImageCache";

const FIT_IMAGE =
  "max-h-[calc(100vh-var(--gallery-height)-76px)] max-w-[calc(100vw-var(--sidebar-width)-32px)] object-contain";
const SPLIT_IMAGE = "pointer-events-none absolute inset-0 h-full w-full object-contain";
const LOADER_DELAY_MS = 150;

interface Props {
  photo: PhotoItem;
  targetLocked: boolean;
  viewMode: ViewMode;
  onSplitStart: (event: PointerEvent<HTMLDivElement>) => void;
}

interface Frame {
  key: string;
  base: HTMLImageElement;
  comparison?: HTMLImageElement;
  before: boolean;
}

export const ViewportPhoto = memo(function ViewportPhoto(props: Props) {
  const projectId = useEditorStore((state) => state.project?.id);
  return <PhotoLayers key={projectId ?? ""} {...props} />;
});

function resultUrl(photo: PhotoItem) {
  const url = convertFileSrc(photo.processedPath ?? photo.path);
  if (!photo.processedPath || (photo.undoCount == null && photo.appliedSignature == null))
    return url;
  // Tauri resolves the URI path. The query separates browser cache entries if
  // a saved version changes while reusing the same native output path.
  const revision = encodeURIComponent(JSON.stringify([photo.undoCount, photo.appliedSignature]));
  return url + (url.includes("?") ? "&" : "?") + "apricotVersion=" + revision;
}

function PhotoLayers({ photo, targetLocked, viewMode, onSplitStart }: Props) {
  const photos = useEditorStore((state) => state.photos);
  const folder = useEditorStore((state) => state.galleryFolder);
  const ordered = useMemo(() => galleryPhotos(photos, folder), [photos, folder]);
  const neighbours = useMemo(() => {
    const index = ordered.findIndex((item) => item.id === photo.id);
    if (index < 0) return [];
    return [ordered[index + 1], ordered[index - 1]]
      .filter(Boolean)
      .map((item) => (viewMode === "before" ? convertFileSrc(item.path) : resultUrl(item)));
  }, [ordered, photo.id, viewMode]);
  const original = convertFileSrc(photo.path);
  const result = photo.processedPath ? resultUrl(photo) : original;
  const before = viewMode === "before" && !!photo.processedPath;
  const primary = before ? original : result;
  const secondary = viewMode === "split" && result !== original ? original : "";
  const key = JSON.stringify([photo.id, original, result, photo.undoCount, before, secondary]);
  const [cache] = useState(() => new ViewportImageCache());
  const [frame, setFrame] = useState<Frame | null>(null);
  const [slow, setSlow] = useState("");
  const [error, setError] = useState("");
  const container = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    cache.keep([original, result, ...neighbours]);
  }, [cache, original, result, neighbours]);
  useLayoutEffect(() => () => cache.keep([]), [cache]);

  useLayoutEffect(() => {
    let current = true;
    const cached = cache.ready(primary);
    const other = secondary ? cache.ready(secondary) : undefined;
    setError("");
    setSlow("");
    if (cached && (!secondary || other)) {
      setFrame({ key, base: cached, comparison: other, before });
      return;
    }
    const timer = window.setTimeout(() => {
      if (current) setSlow(key);
    }, LOADER_DELAY_MS);
    Promise.all([
      cache.load(primary, "high"),
      secondary ? cache.load(secondary, "high") : undefined,
    ])
      .then(([base, comparison]) => {
        if (current) setFrame({ key, base, comparison, before });
      })
      .catch(() => {
        if (current) {
          setFrame(null);
          setError(key);
        }
      })
      .finally(() => window.clearTimeout(timer));
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [before, cache, key, primary, secondary]);

  useEffect(() => {
    if (frame?.key !== key) return;
    // Prepare the comparison source first, then the current gallery neighbours.
    cache.warm([original, result, ...neighbours]);
    return () => cache.warm([]);
  }, [cache, frame?.key, key, neighbours, original, result]);

  useLayoutEffect(() => {
    const host = container.current;
    if (!host) return;
    if (!frame) {
      host.replaceChildren();
      return;
    }
    const { base, comparison } = frame;
    base.className = FIT_IMAGE;
    base.style.clipPath = "";
    base.alt = frame.before ? "До" : "После";
    if (comparison) {
      comparison.className = SPLIT_IMAGE;
      comparison.style.clipPath = "inset(0 calc(100% - var(--viewport-split, 50%)) 0 0)";
      comparison.alt = "До";
      host.replaceChildren(base, comparison);
    } else {
      host.replaceChildren(base);
    }
  }, [frame]);

  const holding = !!frame && frame.key !== key;
  return (
    <div className="relative flex items-center justify-center">
      <div
        ref={container}
        style={holding && targetLocked ? { visibility: "hidden" } : undefined}
        data-viewport-frame
        aria-hidden={holding || undefined}
        className="relative flex items-center justify-center"
      />
      {error === key ? (
        <div className="rounded-lg bg-[#2C2C2E] px-4 py-3 text-xs text-white/60" role="alert">
          Не удалось открыть фото
        </div>
      ) : slow === key && frame?.key !== key ? (
        <div
          className={`pointer-events-none rounded-lg bg-[#2C2C2E] px-4 py-3 text-xs text-white/60 ${frame ? "absolute" : ""}`}
          role="status"
        >
          Загрузка фото…
        </div>
      ) : null}
      {!holding && frame?.comparison && (
        <div
          onMouseDown={(event) => event.stopPropagation()}
          onPointerDown={onSplitStart}
          style={{ left: "var(--viewport-split, 50%)" }}
          className="absolute inset-y-0 z-10 w-0.5 -translate-x-1/2 cursor-ew-resize bg-white/90"
        >
          <div className="absolute top-1/2 left-1/2 flex h-7 w-7 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full border border-white/25 bg-[#1C1C1E]/90 text-[10px] font-semibold text-white backdrop-blur-md">
            ⇄
          </div>
        </div>
      )}
    </div>
  );
}
