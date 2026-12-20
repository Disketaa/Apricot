import { type StudioImagePoint, StudioImageSurface } from "@shared/ui";
import React, { useEffect, useRef, useState } from "react";

import { getMacroFrame, type MacroFrameMetadata } from "./macroTimeline";

interface Props {
  children?: React.ReactNode;
  forcedId?: string;
  frames: MacroFrameMetadata[];
  events: EventTarget;
  points?: StudioImagePoint[];
  highlightedId?: string | null;
}

export const MacroHistoryPreview: React.FC<Props> = ({
  frames,
  events,
  children,
  forcedId,
  points = [],
  highlightedId = null,
}) => {
  const [selected, setId] = useState<string | null>(null);
  const id = forcedId ?? selected;
  const [src, setSrc] = useState("");
  const displayedUrl = useRef("");
  useEffect(() => () => URL.revokeObjectURL(displayedUrl.current), []);
  useEffect(() => {
    setId(frames[0]?.id ?? null);
    const select = (event: Event) => setId((event as CustomEvent<string | null>).detail);
    events.addEventListener("frame", select);
    return () => events.removeEventListener("frame", select);
  }, [events, frames]);
  useEffect(() => {
    let cancelled = false;
    if (!id) {
      setSrc("");
      URL.revokeObjectURL(displayedUrl.current);
      displayedUrl.current = "";
    }
    if (id)
      void getMacroFrame(id)
        .then(async (frame) => {
          if (!cancelled && frame) {
            const url = URL.createObjectURL(frame.image);
            const image = new Image();
            image.src = url;
            try {
              await image.decode();
            } catch {
              URL.revokeObjectURL(url);
              return;
            }
            if (cancelled) {
              URL.revokeObjectURL(url);
              return;
            }
            const previousUrl = displayedUrl.current;
            displayedUrl.current = url;
            setSrc(url);
            if (previousUrl) URL.revokeObjectURL(previousUrl);
          }
        })
        .catch(() => {});
    return () => {
      cancelled = true;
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
          preserveBrightnessWhenDisabled
          onPoint={() => {}}
        />
      )}
      <span className="absolute left-2 top-2 z-10 rounded bg-black/70 px-2 py-1 text-xs text-white">
        История
      </span>
      {children}
    </div>
  );
};
