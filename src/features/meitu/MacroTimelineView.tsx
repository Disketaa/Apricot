import { useVirtualizer } from "@tanstack/react-virtual";
import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import type { MacroAction } from "./macroModel";
import { frameAtTime, type MacroFrameMetadata } from "./macroTimeline";
import { projectMacroTimeline } from "./macroTimelineProjection";

interface Props {
  scenarioId: string | null;
  actions: MacroAction[];
  frames: MacroFrameMetadata[];
  disabled: boolean;
  imageWidth: number;
  imageHeight: number;
  focusActionId?: string | null;
  playbackStepId?: string | null;
  completedStepIds?: string[] | null;
  onFrame: (id: string | null) => void;
}

const SEGMENT_WIDTH = 240;

export const MacroTimeline: React.FC<Props> = ({
  scenarioId,
  actions,
  frames,
  disabled,
  imageWidth,
  imageHeight,
  focusActionId = null,
  playbackStepId = null,
  completedStepIds = null,
  onFrame,
}) => {
  const projection = useMemo(() => projectMacroTimeline(actions, frames), [actions, frames]);
  const scroller = useRef<HTMLDivElement>(null);
  const playhead = useRef<HTMLDivElement>(null);
  const pendingTime = useRef(0);
  const activePointer = useRef<number | null>(null);
  const animation = useRef<number | null>(null);
  const lastFrame = useRef<string | null>(null);
  const zoomAnchor = useRef<{ seconds: number; x: number } | null>(null);
  const manuallyZoomed = useRef(false);
  const [time, setTime] = useState(0);
  const [scale, setScale] = useState(48);
  const [viewportWidth, setViewportWidth] = useState(0);
  const duration = projection.duration;
  // Layout must cover every rendered mark, including disabled actions and
  // manual frames that sit beyond the computed execution duration.
  const extent = Math.max(
    duration,
    ...projection.frames.map((f) => f.timelineMs),
    ...projection.actions.map(
      (a) => (a.timelineMs ?? 0) + (a.type === "swipe" ? Math.min(a.durationMs, 500) : 0)
    )
  );
  const width = Math.max(viewportWidth, SEGMENT_WIDTH, (extent / 1000) * scale + 48);
  const virtual = useVirtualizer({
    count: Math.ceil(width / SEGMENT_WIDTH),
    getScrollElement: () => scroller.current,
    estimateSize: () => SEGMENT_WIDTH,
    horizontal: true,
    overscan: 1,
  });

  useEffect(() => {
    if (!manuallyZoomed.current && viewportWidth > 48 && extent > 0) {
      setScale(Math.max(4, Math.min(4096, (viewportWidth - 48) / (extent / 1000))));
    }
  }, [extent, viewportWidth]);
  useEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const observer = new ResizeObserver(() => setViewportWidth(element.clientWidth));
    observer.observe(element);
    setViewportWidth(element.clientWidth);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    const element = scroller.current;
    if (!element) return;
    // Zoom-out limit: content fits the viewport, no empty seconds beyond it.
    const minScale = extent > 0 ? Math.max(4, (viewportWidth - 48) / (extent / 1000)) : 4;
    const wheel = (event: WheelEvent) => {
      if (disabled || event.deltaY === 0) return;
      event.preventDefault();
      manuallyZoomed.current = true;
      const x = event.clientX - element.getBoundingClientRect().left;
      const seconds = (element.scrollLeft + x) / scale;
      zoomAnchor.current = { seconds, x };
      setScale(Math.max(minScale, Math.min(4096, scale * Math.exp(-event.deltaY * 0.0015))));
    };
    element.addEventListener("wheel", wheel, { passive: false });
    return () => element.removeEventListener("wheel", wheel);
  }, [disabled, scale, viewportWidth, extent]);
  useLayoutEffect(() => {
    if (zoomAnchor.current && scroller.current) {
      scroller.current.scrollLeft = zoomAnchor.current.seconds * scale - zoomAnchor.current.x;
      zoomAnchor.current = null;
    }
  }, [scale]);
  useEffect(
    () => () => {
      if (animation.current !== null) cancelAnimationFrame(animation.current);
    },
    []
  );
  useEffect(() => {
    if (
      activePointer.current !== null &&
      scroller.current?.hasPointerCapture(activePointer.current)
    )
      scroller.current.releasePointerCapture(activePointer.current);
    activePointer.current = null;
    if (animation.current !== null) cancelAnimationFrame(animation.current);
    animation.current = null;
    lastFrame.current = null;
    pendingTime.current = 0;
    if (playhead.current) playhead.current.style.left = "0px";
    setTime(0);
  }, [scenarioId]);
  const onFrameRef = useRef(onFrame);
  onFrameRef.current = onFrame;
  const lastFocused = useRef<string | null>(null);
  useEffect(() => {
    if (focusActionId === lastFocused.current) return;
    lastFocused.current = focusActionId;
    if (!focusActionId) return;
    const action = projection.actions.find((item) => item.id === focusActionId);
    if (!action) return;
    const element = scroller.current;
    const next = action.timelineMs ?? 0;
    if (element)
      element.scrollTo({
        left: Math.max(0, (next / 1000) * scale - element.clientWidth / 2),
        behavior: "smooth",
      });
    setTime(next);
    if (playhead.current) playhead.current.style.left = `${(next / 1000) * scale}px`;
    const id = frameAtTime(projection.frames, next)?.id ?? null;
    if (id !== lastFrame.current) {
      lastFrame.current = id;
      onFrameRef.current(id);
    }
  }, [focusActionId, projection, scale]);

  const move = (clientX: number) => {
    const element = scroller.current;
    if (!element) return;
    pendingTime.current =
      (Math.max(
        0,
        Math.min(width, clientX - element.getBoundingClientRect().left + element.scrollLeft)
      ) /
        scale) *
      1000;
    if (animation.current !== null) return;
    animation.current = requestAnimationFrame(() => {
      animation.current = null;
      const next = pendingTime.current;
      if (playhead.current) playhead.current.style.left = `${(next / 1000) * scale}px`;
      const id = frameAtTime(projection.frames, next)?.id ?? null;
      if (id !== lastFrame.current) {
        lastFrame.current = id;
        onFrame(id);
      }
    });
  };

  const minimumTickStep = 40 / scale;
  const magnitude = 10 ** Math.floor(Math.log10(minimumTickStep));
  const tickStep =
    [1, 2, 5, 10].map((factor) => factor * magnitude).find((step) => step >= minimumTickStep) ??
    magnitude * 10;
  return (
    <div
      className={`macro-timeline ${disabled && !playbackStepId ? "macro-timeline--disabled" : ""}`}
      aria-label="История сценария"
    >
      <div
        ref={scroller}
        className="macro-timeline__scroll"
        onPointerDown={(event) => {
          if (disabled || event.button !== 0) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          activePointer.current = event.pointerId;
          move(event.clientX);
        }}
        onPointerMove={(event) => {
          if (!disabled && event.currentTarget.hasPointerCapture(event.pointerId))
            move(event.clientX);
        }}
        onPointerUp={(event) => {
          if (event.currentTarget.hasPointerCapture(event.pointerId)) {
            event.currentTarget.releasePointerCapture(event.pointerId);
            activePointer.current = null;
            setTime(pendingTime.current);
          }
        }}
        onPointerCancel={() => {
          activePointer.current = null;
        }}
        onLostPointerCapture={() => {
          activePointer.current = null;
        }}
      >
        <div className="macro-timeline__content" style={{ width }}>
          {virtual.getVirtualItems().map((part) => {
            const start = part.index * SEGMENT_WIDTH;
            const end = Math.min(start + SEGMENT_WIDTH, width);
            const firstTick = Math.ceil(start / scale / tickStep) * tickStep;
            const ticks = [];
            for (let n = Math.round(firstTick / tickStep); n * tickStep * scale < end; n++)
              ticks.push(Number((n * tickStep).toPrecision(8)));
            return (
              <div
                key={part.key}
                className="macro-timeline__segment"
                style={{ left: start, width: end - start }}
              >
                {ticks.map((second) => (
                  <span
                    key={second}
                    className="macro-timeline__tick"
                    style={{ left: second * scale - start }}
                  >
                    {second}с
                  </span>
                ))}
                {projection.actions.map((action, index) => {
                  const x = ((action.timelineMs ?? 0) / 1000) * scale;
                  const swipeWidth =
                    action.type === "swipe" ? (Math.min(action.durationMs, 500) / 1000) * scale : 0;
                  const coordinates =
                    action.type === "swipe"
                      ? `: (${Math.round(action.x * imageWidth)}, ${Math.round(action.y * imageHeight)}) → (${Math.round(action.x2 * imageWidth)}, ${Math.round(action.y2 * imageHeight)})`
                      : "";
                  return x >= start && x < end ? (
                    <span
                      key={action.id}
                      className="macro-timeline__action"
                      data-playback-state={
                        action.id === playbackStepId
                          ? "active"
                          : completedStepIds?.includes(action.id)
                            ? "done"
                            : completedStepIds
                              ? "pending"
                              : undefined
                      }
                      style={{ left: x - start, width: swipeWidth }}
                      title={`${index + 1}. ${action.name}${coordinates}`}
                    >
                      <span className="macro-timeline__diamond" />
                      {action.type === "swipe" && (
                        <>
                          <span className="macro-timeline__swipe-line" />
                          <span className="macro-timeline__diamond macro-timeline__diamond--end" />
                        </>
                      )}
                    </span>
                  ) : null;
                })}
                {projection.frames.map((frame) => {
                  const x = (frame.timelineMs / 1000) * scale;
                  return x >= start && x < end ? (
                    <span
                      key={frame.id}
                      className="macro-timeline__frame"
                      style={{ left: x - start }}
                      title={frame.kind === "initial" ? "Начальное состояние" : "Снимок"}
                    />
                  ) : null;
                })}
              </div>
            );
          })}
          <div
            ref={playhead}
            className="macro-timeline__playhead"
            style={{ left: (time / 1000) * scale }}
          />
        </div>
      </div>
    </div>
  );
};
