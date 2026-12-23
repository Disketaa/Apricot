import type { PhotoItem, ViewMode } from "@shared/types";
import { convertFileSrc } from "@tauri-apps/api/core";
import { memo, type PointerEvent, useState } from "react";

const FIT_IMAGE =
  "max-h-[calc(100vh-var(--gallery-height)-76px)] max-w-[calc(100vw-var(--sidebar-width)-32px)] object-contain";
const HIDDEN_IMAGE = "pointer-events-none absolute inset-0 h-full w-full object-contain opacity-0";

interface Props {
  photo: PhotoItem;
  viewMode: ViewMode;
  onSplitStart: (event: PointerEvent<HTMLDivElement>) => void;
}

interface Thumbnail {
  src: string;
  ratio: number;
}

function thumbnailWidth(ratio: number) {
  return `min(calc(100vw - var(--sidebar-width) - 32px), calc((100vh - var(--gallery-height) - 76px) * ${ratio}))`;
}

export const ViewportPhoto = memo(function ViewportPhoto({ photo, ...props }: Props) {
  const [lastThumbnail, setLastThumbnail] = useState<Thumbnail | null>(null);
  // Favorites move the same result to another folder. Each new export has its own filename.
  const resultName = photo.processedPath?.split(/[\\/]/).pop();
  return (
    <PhotoLayers
      key={JSON.stringify([photo.id, photo.path, resultName, photo.thumbnailPath])}
      photo={photo}
      lastThumbnail={lastThumbnail}
      rememberThumbnail={setLastThumbnail}
      {...props}
    />
  );
});

function PhotoLayers({
  photo,
  viewMode,
  onSplitStart,
  lastThumbnail,
  rememberThumbnail,
}: Props & { lastThumbnail: Thumbnail | null; rememberThumbnail: (thumbnail: Thumbnail) => void }) {
  const [afterReady, setAfterReady] = useState(false);
  const [beforeReady, setBeforeReady] = useState(false);
  const [thumbnailRatio, setThumbnailRatio] = useState(0);
  const [failedSources, setFailedSources] = useState<string[]>([]);
  const afterSrc = convertFileSrc(photo.processedPath ?? photo.path);
  const beforeSrc = photo.processedPath ? convertFileSrc(photo.path) : "";
  const thumbnailSrc = photo.thumbnailPath ? convertFileSrc(photo.thumbnailPath) : "";
  const isBefore = Boolean(beforeSrc) && viewMode === "before";
  const isSplit = Boolean(beforeSrc) && viewMode === "split" && beforeReady && afterReady;
  const showAfter = !isBefore && afterReady;
  const showBefore = isBefore && beforeReady;
  const showPreview = !showAfter && !showBefore;
  const waitingForProcessed = Boolean(photo.processedPath) && !isBefore && !afterReady;
  const showThumbnail = showPreview && thumbnailRatio > 0;
  const previous = showPreview && !showThumbnail && !waitingForProcessed ? lastThumbnail : null;
  const showingError = failedSources.includes(isBefore ? beforeSrc : afterSrc);

  return (
    <div className="relative flex items-center justify-center">
      {previous && !showingError && (
        <img
          src={previous.src}
          alt=""
          draggable={false}
          className={FIT_IMAGE}
          style={{ width: thumbnailWidth(previous.ratio) }}
        />
      )}
      {showPreview && !showThumbnail && (!previous || showingError) && (
        <div className="rounded-lg bg-[#2C2C2E] px-4 py-3 text-xs text-white/60" role="status">
          {showingError ? "Не удалось открыть фото" : "Загрузка фото…"}
        </div>
      )}
      {thumbnailSrc && (
        <img
          src={thumbnailSrc}
          alt=""
          draggable={false}
          className={
            showThumbnail
              ? `${FIT_IMAGE} ${waitingForProcessed ? "scale-105 blur-2xl brightness-75" : ""}`
              : HIDDEN_IMAGE
          }
          style={showThumbnail ? { width: thumbnailWidth(thumbnailRatio) } : undefined}
          onLoad={(event) => {
            const { naturalWidth, naturalHeight } = event.currentTarget;
            const ratio = naturalWidth / naturalHeight;
            setThumbnailRatio(ratio);
            rememberThumbnail({ src: thumbnailSrc, ratio });
          }}
        />
      )}
      <img
        src={afterSrc}
        alt={showAfter ? "После" : ""}
        decoding="async"
        draggable={false}
        className={showAfter ? FIT_IMAGE : HIDDEN_IMAGE}
        onLoad={() => setAfterReady(true)}
        onError={() => setFailedSources((sources) => [...sources, afterSrc])}
      />
      {beforeSrc && (
        <img
          src={beforeSrc}
          alt={showBefore || isSplit ? "До" : ""}
          decoding="async"
          draggable={false}
          style={
            isSplit
              ? { clipPath: "inset(0 calc(100% - var(--viewport-split, 50%)) 0 0)" }
              : undefined
          }
          className={
            isSplit
              ? "pointer-events-none absolute inset-0 h-full w-full object-contain"
              : showBefore
                ? FIT_IMAGE
                : HIDDEN_IMAGE
          }
          onLoad={({ currentTarget }) => {
            setBeforeReady(true);
            // Warm the already-loaded original before the first comparison drag.
            // Switching photos may abort decode; it never changes readiness.
            void currentTarget.decode().catch(() => undefined);
          }}
          onError={() => setFailedSources((sources) => [...sources, beforeSrc])}
        />
      )}
      {isSplit && (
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
