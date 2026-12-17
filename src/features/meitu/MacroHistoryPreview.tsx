import { type StudioImagePoint, StudioImageSurface } from "@shared/ui";
import React, { useEffect, useState } from "react";

import { getMacroFrame, type MacroFrameMetadata } from "./macroTimeline";

interface Props {
  frames: MacroFrameMetadata[];
  events: EventTarget;
  points?: StudioImagePoint[];
  highlightedId?: string | null;
}

export const MacroHistoryPreview: React.FC<Props> = ({
  frames,
  events,
  points = [],
  highlightedId = null,
}) => {
  const [id, setId] = useState<string | null>(null);
  const [src, setSrc] = useState("");
  useEffect(() => {
    setId(frames[0]?.id ?? null);
    const select = (event: Event) => setId((event as CustomEvent<string | null>).detail);
    events.addEventListener("frame", select);
    return () => events.removeEventListener("frame", select);
  }, [events, frames]);
  useEffect(() => {
    let cancelled = false;
    let url = "";
    setSrc("");
    if (id)
      void getMacroFrame(id)
        .then((frame) => {
          if (!cancelled && frame) {
            url = URL.createObjectURL(frame.image);
            setSrc(url);
          }
        })
        .catch(() => {
          if (!cancelled) setSrc("");
        });
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
    };
  }, [id]);
  return (
    <div className="meitu-preview-box relative">
      {src && (
        <StudioImageSurface
          src={src}
          points={points}
          highlightedId={highlightedId}
          disabled
          onPoint={() => {}}
        />
      )}
      <span className="absolute left-2 top-2 z-10 rounded bg-black/70 px-2 py-1 text-xs text-white">
        История
      </span>
    </div>
  );
};
