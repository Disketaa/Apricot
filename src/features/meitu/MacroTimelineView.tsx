import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";
import { useVirtualizer } from "@tanstack/react-virtual";
import { SquareDashed } from "lucide-react";
import React, { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import type { MacroAction } from "./macroModel";
import { frameAtTime, type MacroFrameMetadata } from "./macroTimeline";
import { projectMacroTimeline } from "./macroTimelineProjection";

function waitColor(action: MacroAction) {
  if (!action.enabled) return undefined;
  if (action.wait?.mode === "change") return STUDIO_ACCENTS.sky;
  if (action.wait?.mode === "result") return STUDIO_ACCENTS.mint;
  return undefined;
}

interface Props {
  initialDelayMs?: number;
  waitStatus?: string;
  scenarioId: string | null;
  actions: MacroAction[];
  frames: MacroFrameMetadata[];
  disabled: boolean;
  imageWidth: number;
  imageHeight: number;
  focusActionId?: string | null;
  playbackStepId?: string | null;
  highlightedActionId?: string | null;
  completedStepIds?: string[] | null;
  onFrame: (id: string | null, hover?: MacroFrameMetadata[]) => void;
  onCurrentAction: (id: string | null) => void;
}

const SEGMENT_WIDTH = 240;

export const MacroTimeline: React.FC<Props> = ({
  initialDelayMs,
  waitStatus,
  scenarioId,
  actions,
  frames,
  disabled,
  imageWidth,
  imageHeight,
  focusActionId = null,
  playbackStepId = null,
  highlightedActionId = null,
  completedStepIds = null,
  onFrame,
  onCurrentAction,
}) => {
  const projection = useMemo(
    () => projectMacroTimeline(actions, frames, initialDelayMs),
    [actions, frames, initialDelayMs]
  );
  const displayedActions = useMemo(
    () =>
      projection.actions.map((action) => ({
        ...action,
        timelineMs: Math.max(
          0,
          (action.timelineMs ?? 0) - (action.enabled && !action.wait ? action.delayMs : 0)
        ),
      })),
    [projection.actions]
  );
  const scroller = useRef<HTMLDivElement>(null);
  const playhead = useRef<HTMLDivElement>(null);
  const pendingTime = useRef(0);
  const activePointer = useRef<number | null>(null);
  const animation = useRef<number | null>(null);
  const lastFrame = useRef<string | null | undefined>(null);
  const zoomAnchor = useRef<{ seconds: number; x: number } | null>(null);
  const manuallyZoomed = useRef(false);
  const [time, setTime] = useState(0);
  const [dragging, setDragging] = useState(false);
  const [scale, setScale] = useState(48);
  const [viewportWidth, setViewportWidth] = useState(0);
  const duration = projection.duration;
  // Only deliberately positioned manual frames can extend the ruler.
  const extent = Math.max(
    duration,
    ...projection.frames.filter((frame) => frame.kind === "manual").map((frame) => frame.timelineMs)
  );
  const width = Math.max(viewportWidth, (extent / 1000) * scale + 48);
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
    setDragging(false);
    if (animation.current !== null) cancelAnimationFrame(animation.current);
    animation.current = null;
    lastFrame.current = null;
    pendingTime.current = 0;
    if (playhead.current) playhead.current.style.left = "0px";
    setTime(0);
    onCurrentAction(null);
  }, [scenarioId]);
  const onFrameRef = useRef(onFrame);
  onFrameRef.current = onFrame;
  const lastFocused = useRef<string | null>(null);
  useEffect(() => {
    if (focusActionId === lastFocused.current) return;
    lastFocused.current = focusActionId;
    if (!focusActionId) return;
    const action = displayedActions.find((item) => item.id === focusActionId);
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
    if (!disabled) {
      const target =
        projection.frames.find(
          (frame) => frame.kind === "afterAction" && frame.actionId === action.id
        ) ?? frameAtTime(projection.frames, next);
      // The first scrub must interrupt even a hover headed for the same frame.
      lastFrame.current = undefined;
      onFrameRef.current(target?.id ?? null, projection.frames);
    }
  }, [focusActionId, projection, displayedActions, scale, disabled]);

  const move = (clientX: number) => {
    const element = scroller.current;
    if (!element) return;
    const bounds = element.getBoundingClientRect();
    const visibleX = Math.max(bounds.left, Math.min(bounds.left + element.clientWidth, clientX));
    pendingTime.current = Math.min(
      extent,
      (Math.max(0, visibleX - bounds.left + element.scrollLeft) / scale) * 1000
    );
    if (animation.current !== null) return;
    animation.current = requestAnimationFrame(() => {
      animation.current = null;
      const next = pendingTime.current;
      if (playhead.current) playhead.current.style.left = `${(next / 1000) * scale}px`;
      const precedingActions = displayedActions.filter(
        (action) => action.enabled && (action.timelineMs ?? 0) <= next
      );
      const currentAction = precedingActions[precedingActions.length - 1];
      onCurrentAction(currentAction?.id ?? null);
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
      {waitStatus && (
        <span className="absolute right-2 top-1 z-10 text-xs tabular-nums pointer-events-none">
          {waitStatus}
        </span>
      )}
      <div
        ref={scroller}
        className={`macro-timeline__scroll ${dragging ? "macro-timeline__scroll--dragging" : ""}`}
        onPointerDown={(event) => {
          if (disabled || event.button !== 0) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          activePointer.current = event.pointerId;
          setDragging(true);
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
            setDragging(false);
            setTime(pendingTime.current);
          }
        }}
        onPointerCancel={() => {
          activePointer.current = null;
          setDragging(false);
        }}
        onLostPointerCapture={() => {
          activePointer.current = null;
          setDragging(false);
        }}
      >
        <div className="macro-timeline__content" style={{ width }}>
          {displayedActions.map((action, index) => {
            const start = action.timelineMs ?? 0;
            const end =
              displayedActions[index + 1]?.timelineMs ??
              start +
                (action.enabled
                  ? action.delayMs +
                    (action.type === "swipe" ? Math.min(action.durationMs, 500) : 0)
                  : 0);
            return (
              <div
                key={action.id}
                className="macro-timeline__connection"
                data-swipe={action.type === "swipe" || undefined}
                data-highlighted={
                  action.id === (playbackStepId ?? highlightedActionId) || undefined
                }
                style={{
                  left: (start / 1000) * scale,
                  width: ((end - start) / 1000) * scale,
                  backgroundColor: waitColor(action),
                }}
              />
            );
          })}
          {virtual.getVirtualItems().map((part) => {
            const start = part.index * SEGMENT_WIDTH;
            const end = Math.min(start + SEGMENT_WIDTH, width);
            const firstTick = Math.ceil(start / scale / tickStep) * tickStep;
            const ticks = [];
            for (
              let n = Math.round(firstTick / tickStep);
              n * tickStep * scale < end && n * tickStep <= extent / 1000;
              n++
            )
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
                {displayedActions.map((action, index) => {
                  const x = ((action.timelineMs ?? 0) / 1000) * scale;
                  const sameTime = displayedActions.filter(
                    (item) => item.timelineMs === action.timelineMs
                  );
                  const showCount =
                    sameTime.length > 1 && sameTime[sameTime.length - 1]?.id === action.id;
                  const color =
                    waitColor(action) ??
                    (showCount ? sameTime.map(waitColor).find(Boolean) : undefined);
                  const groupHighlighted = sameTime.some(
                    (item) => item.id === (playbackStepId ?? highlightedActionId)
                  );
                  const highlighted = action.id === (playbackStepId ?? highlightedActionId);
                  const delayWidth = (action.enabled ? action.delayMs / 1000 : 0) * scale;
                  const swipeWidth =
                    action.enabled && action.type === "swipe"
                      ? (Math.min(action.durationMs, 500) / 1000) * scale
                      : 0;
                  const coordinates =
                    action.type === "swipe"
                      ? `: (${Math.round(action.x * imageWidth)}, ${Math.round(action.y * imageHeight)}) → (${Math.round(action.x2 * imageWidth)}, ${Math.round(action.y2 * imageHeight)})`
                      : "";
                  return x >= start && x < end ? (
                    <span
                      key={action.id}
                      className="macro-timeline__action"
                      data-highlighted={highlighted || undefined}
                      data-playback-state={
                        action.id === playbackStepId
                          ? "active"
                          : completedStepIds?.includes(action.id)
                            ? "done"
                            : completedStepIds
                              ? "pending"
                              : undefined
                      }
                      data-adaptive={color ? true : undefined}
                      style={{ left: x - start, width: delayWidth + swipeWidth, color }}
                      title={`${index + 1}. ${action.name}${coordinates}`}
                    >
                      {swipeWidth > 0 && (
                        <>
                          <span
                            className="macro-timeline__swipe-line"
                            style={{ width: swipeWidth }}
                          />
                          <span className="macro-timeline__diamond" style={{ left: swipeWidth }} />
                        </>
                      )}
                      {(showCount || sameTime.length === 1) &&
                        sameTime.some(
                          (item) => item.wait?.mode === "change" || item.wait?.mode === "result"
                        ) && (
                          <SquareDashed
                            size={12}
                            strokeWidth={1.5}
                            aria-label="Область ожидания"
                            className="pointer-events-none absolute -top-4 left-0 -translate-x-1/2 motion-safe:transition-opacity"
                            style={{ opacity: groupHighlighted ? 1 : 0.65 }}
                          />
                        )}
                      <span
                        data-group-highlighted={(showCount && groupHighlighted) || undefined}
                        className={`macro-timeline__diamond ${showCount ? "macro-timeline__diamond--group" : ""}`}
                      >
                        {showCount && <span>{sameTime.length}</span>}
                      </span>
                    </span>
                  ) : null;
                })}
              </div>
            );
          })}
          <div
            ref={playhead}
            className="macro-timeline__playhead"
            style={{ left: (Math.min(time, extent) / 1000) * scale }}
          />
        </div>
      </div>
    </div>
  );
};
