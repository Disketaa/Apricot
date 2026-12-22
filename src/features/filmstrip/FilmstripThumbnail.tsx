import { generateProjectThumbnail } from "@shared/lib/tauri";
import { StudioLoadingGradient } from "@shared/ui";
import { useEffect, useState } from "react";

interface Props {
  src: string | null;
  projectId: string;
  photoId: string;
  processedPath?: string;
  alt: string;
  processing: boolean;
  queued: boolean;
}

const thumbnailCache = new Map<string, Promise<ArrayBuffer>>();
const THUMBNAIL_CACHE_LIMIT = 32;

function getProcessedThumbnail(projectId: string, photoId: string, path: string) {
  const key = JSON.stringify([projectId, photoId, path]);
  const cached = thumbnailCache.get(key);
  if (cached) {
    thumbnailCache.delete(key);
    thumbnailCache.set(key, cached);
    return cached;
  }
  const request = generateProjectThumbnail(projectId, photoId, path).catch((error: unknown) => {
    if (thumbnailCache.get(key) === request) thumbnailCache.delete(key);
    throw error;
  });
  thumbnailCache.set(key, request);
  while (thumbnailCache.size > THUMBNAIL_CACHE_LIMIT) {
    const first = thumbnailCache.keys().next().value;
    if (first === undefined) break;
    thumbnailCache.delete(first);
  }
  return request;
}

export function FilmstripThumbnail({
  src,
  projectId,
  photoId,
  processedPath,
  alt,
  processing,
  queued,
}: Props) {
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");

  const [processedSrc, setProcessedSrc] = useState<string | null>(null);
  useEffect(() => {
    if (!processedPath) return;
    let disposed = false;
    let url: string | undefined;
    void getProcessedThumbnail(projectId, photoId, processedPath)
      .then((bytes) => {
        if (disposed) return;
        url = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
        setProcessedSrc(url);
      })
      .catch(() => {
        if (!disposed) setStatus("error");
      });
    return () => {
      disposed = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [projectId, photoId, processedPath]);
  const visibleSrc = processedPath ? processedSrc : src;
  return (
    <>
      {status === "loading" && !processing && (
        <StudioLoadingGradient bandClassName="w-[140%] via-white/[0.12]" />
      )}
      {visibleSrc && (
        <img
          src={visibleSrc}
          alt={alt}
          decoding="async"
          draggable={false}
          onLoad={() => setStatus("ready")}
          onError={() => setStatus("error")}
          className={`absolute inset-0 h-full w-full object-cover transition-[opacity,filter,transform] duration-200 motion-reduce:transition-none ${
            status === "ready" ? "opacity-100" : "opacity-0"
          } ${processing || queued ? "scale-105 blur-[12px] brightness-[0.72]" : ""} ${processing ? "motion-safe:animate-pulse" : ""}`}
        />
      )}
    </>
  );
}
