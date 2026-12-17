import { StudioLoadingGradient } from "@shared/ui";
import { useState } from "react";

interface Props {
  src: string;
  alt: string;
  processing: boolean;
  queued: boolean;
}

export function FilmstripThumbnail({ src, alt, processing, queued }: Props) {
  const [status, setStatus] = useState<"loading" | "ready" | "error">("loading");

  return (
    <>
      {status === "loading" && !processing && (
        <StudioLoadingGradient bandClassName="w-[140%] via-white/[0.12]" />
      )}
      <img
        src={src}
        alt={alt}
        decoding="async"
        draggable={false}
        onLoad={() => setStatus("ready")}
        onError={() => setStatus("error")}
        className={`absolute inset-0 h-full w-full object-cover transition-[opacity,filter,transform] duration-200 motion-reduce:transition-none ${
          status === "ready" ? "opacity-100" : "opacity-0"
        } ${processing ? "animate-blur-breathe scale-105" : queued ? "scale-105 blur-[3px] brightness-60" : ""}`}
      />
    </>
  );
}
