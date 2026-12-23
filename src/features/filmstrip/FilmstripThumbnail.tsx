import { generateProjectThumbnail } from "@shared/lib/tauri";
import { memo, useEffect, useRef, useState } from "react";

import { createThumbnailQueue } from "./thumbnailQueue";

interface Props {
  src: string | null;
  projectId: string;
  photoId: string;
  processedPath?: string;
  alt: string;
  priority: number;
}

const subscribe = createThumbnailQueue({
  concurrency: 3,
  entryLimit: 160,
  byteLimit: 12 * 1024 * 1024,
  createUrl: (bytes) => URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" })),
  revokeUrl: (url) => URL.revokeObjectURL(url),
});

const imageClass = "absolute inset-0 h-full w-full object-cover";

export const FilmstripThumbnail = memo(function FilmstripThumbnail({
  src,
  projectId,
  photoId,
  processedPath,
  alt,
  priority,
}: Props) {
  const latestPriority = useRef(priority);
  latestPriority.current = priority;
  const [processedSrc, setProcessedSrc] = useState<string | null>(null);
  const [processedStatus, setProcessedStatus] = useState<"loading" | "ready" | "error">("loading");

  useEffect(() => {
    if (!processedPath) return;
    return subscribe(
      JSON.stringify([projectId, photoId, processedPath]),
      () => generateProjectThumbnail(projectId, photoId, processedPath),
      (url) => {
        if (url) setProcessedSrc(url);
        else setProcessedStatus("error");
      },
      () => latestPriority.current
    );
  }, [projectId, photoId, processedPath]);

  const hasProcessedImage = processedStatus === "ready";
  const showOriginal = src && (!processedPath || processedStatus === "loading");
  return (
    <>
      {showOriginal && (
        <img
          src={src}
          alt={alt}
          decoding="async"
          draggable={false}
          onError={(event) => {
            event.currentTarget.hidden = true;
          }}
          className={`${imageClass} ${processedPath ? "opacity-55" : ""}`}
        />
      )}
      {processedSrc && processedStatus !== "error" && (
        <img
          src={processedSrc}
          alt={hasProcessedImage ? alt : ""}
          aria-hidden={!hasProcessedImage}
          decoding="async"
          draggable={false}
          onLoad={() => setProcessedStatus("ready")}
          onError={() => setProcessedStatus("error")}
          className={`${imageClass} ${hasProcessedImage ? "" : "invisible"}`}
        />
      )}
    </>
  );
});
