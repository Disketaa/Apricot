import { type StudioImagePoint, StudioImageSurface } from "@shared/ui";
import React, { useEffect, useRef, useState } from "react";

import { getMacroFrame, type MacroFrameMetadata } from "./macroTimeline";
import { hoverFrames } from "./macroTimelineProjection";

interface FrameSelection {
  id: string | null;
  hover?: MacroFrameMetadata[];
}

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
  const [selected, setSelection] = useState<FrameSelection>({ id: null });
  const displayedId = useRef<string | null>(null);
  const [src, setSrc] = useState("");
  const displayedUrl = useRef("");
  useEffect(() => () => URL.revokeObjectURL(displayedUrl.current), []);
  useEffect(() => {
    setSelection({ id: frames[0]?.id ?? null });
    const select = (event: Event) => setSelection((event as CustomEvent<FrameSelection>).detail);
    events.addEventListener("frame", select);
    return () => events.removeEventListener("frame", select);
  }, [events, frames]);
  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    const id = forcedId ?? selected.id;
    if (!id) {
      setSrc("");
      displayedId.current = null;
      URL.revokeObjectURL(displayedUrl.current);
      displayedUrl.current = "";
      return;
    }
    const sequence =
      !forcedId && selected.hover && !window.matchMedia("(prefers-reduced-motion: reduce)").matches
        ? hoverFrames(selected.hover, displayedId.current, id)
        : [id];
    const show = async (index: number) => {
      const next = sequence[index];
      const frame = await getMacroFrame(next).catch(() => null);
      if (cancelled) return;
      if (frame) {
        const url = URL.createObjectURL(frame.image);
        const image = new Image();
        image.src = url;
        const decoded = await image.decode().then(
          () => true,
          () => false
        );
        if (cancelled || !decoded) URL.revokeObjectURL(url);
        else {
          const previousUrl = displayedUrl.current;
          displayedUrl.current = url;
          displayedId.current = next;
          setSrc(url);
          if (previousUrl) URL.revokeObjectURL(previousUrl);
        }
      }
      if (!cancelled && index + 1 < sequence.length)
        timer = window.setTimeout(() => void show(index + 1), 56);
    };
    void show(0);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [forcedId, selected]);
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
