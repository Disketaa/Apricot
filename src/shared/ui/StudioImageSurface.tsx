import React, { useEffect, useRef, useState } from "react";

import { DESIGN_TOKENS } from "../tokens/designTokens";
import { StudioLoadingGradient } from "./StudioLoadingGradient";

export interface StudioImagePoint {
  pressed?: boolean;
  id?: string;
  x: number;
  y: number;
  x2?: number;
  y2?: number;
  disabled?: boolean;
  playbackState?: "active" | "done" | "pending";
  delayMs?: number;
  durationMs?: number;
}

// A gesture shorter than this distance (in image fractions) counts as a tap.
const TAP_MAX_DISTANCE = 0.03;
const pointClass =
  "studio-gesture-point pointer-events-none absolute flex h-6 w-6 -translate-x-1/2 -translate-y-1/2 items-center justify-center rounded-full text-[10px] font-semibold shadow-lg ring-2 tabular-nums";
const activePointClass = "z-10 bg-[#FB9F3A] text-[#321b05] ring-[#ffd4a2]";

interface ImageGesture {
  move: (x: number, y: number) => void;
  end: (x: number, y: number, swipe: boolean) => void;
  cancel: () => void;
}

interface ActivePointer {
  pointerId: number;
  x: number;
  y: number;
  gesture?: ImageGesture;
}

function cancelPointer(pointer: { current: ActivePointer | null }) {
  const active = pointer.current;
  pointer.current = null;
  active?.gesture?.cancel();
}

export const StudioImageSurface: React.FC<{
  src: string;
  points: StudioImagePoint[];
  highlightedId?: string | null;
  disabled?: boolean;
  loading?: boolean;
  playing?: boolean;
  inputs?: { key: string; index: number }[];
  onInputEnd?: (key: string) => void;
  preserveBrightnessWhenDisabled?: boolean;
  liveCanvasRef?: React.Ref<HTMLCanvasElement>;
  onPoint: (x: number, y: number) => void;
  beginGesture?: (x: number, y: number) => ImageGesture | undefined;
}> = ({
  src,
  points,
  highlightedId,
  disabled,
  loading,
  playing,
  inputs,
  onInputEnd,
  preserveBrightnessWhenDisabled,
  liveCanvasRef,
  onPoint,
  beginGesture,
}) => {
  const buttonRef = useRef<HTMLButtonElement>(null);
  const gestureRef = useRef<ActivePointer | null>(null);
  const [natural, setNatural] = useState<{ width: number; height: number } | null>({
    width: 374,
    height: 805,
  });
  const [box, setBox] = useState<{ width: number; height: number }>({ width: 0, height: 0 });
  useEffect(() => {
    const cancel = () => cancelPointer(gestureRef);
    if (disabled) cancel();
    window.addEventListener("blur", cancel);
    return () => {
      window.removeEventListener("blur", cancel);
      cancel();
    };
  }, [disabled]);
  useEffect(() => {
    const element = buttonRef.current;
    if (!element) return;
    const observer = new ResizeObserver(() => {
      setBox({ width: element.clientWidth, height: element.clientHeight });
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  // The image is rendered with object-contain, so clicks and markers are mapped
  // through the actually rendered image rect, not the whole button box.
  const imageRect = (() => {
    if (!natural?.width || !natural.height || !box.width || !box.height)
      return { left: 0, top: 0, width: 100, height: 100 };
    const scale = Math.min(box.width / natural.width, box.height / natural.height);
    const width = natural.width * scale;
    const height = natural.height * scale;
    return {
      left: (((box.width - width) / 2) * 100) / box.width,
      top: (((box.height - height) / 2) * 100) / box.height,
      width: (width * 100) / box.width,
      height: (height * 100) / box.height,
    };
  })();
  const toImagePoint = (clientX: number, clientY: number, rect: DOMRect) => ({
    x: (((clientX - rect.left) / rect.width) * 100 - imageRect.left) / imageRect.width,
    y: (((clientY - rect.top) / rect.height) * 100 - imageRect.top) / imageRect.height,
  });
  const pointerPoint = (event: React.PointerEvent<HTMLButtonElement>) => {
    const { x, y } = toImagePoint(
      event.clientX,
      event.clientY,
      event.currentTarget.getBoundingClientRect()
    );
    return { x: Math.min(1, Math.max(0, x)), y: Math.min(1, Math.max(0, y)) };
  };
  const isHighlighted = (point: StudioImagePoint) =>
    highlightedId !== null && highlightedId !== undefined && point.id === highlightedId;
  const highlightedIndex = points.findIndex(isHighlighted);
  const isVisiblePoint = (index: number) =>
    !playing && highlightedIndex >= 0 && Math.abs(index - highlightedIndex) <= 1;
  return (
    <button
      ref={buttonRef}
      type="button"
      disabled={disabled}
      aria-label="Превью Meitu: нажмите для записи действия"
      aria-busy={loading || undefined}
      onPointerDown={(event) => {
        if (event.button !== 0 || gestureRef.current) return;
        const point = toImagePoint(
          event.clientX,
          event.clientY,
          event.currentTarget.getBoundingClientRect()
        );
        if (point.x < 0 || point.x > 1 || point.y < 0 || point.y > 1) return;
        const gesture = beginGesture?.(point.x, point.y);
        if (beginGesture && !gesture) return;
        gestureRef.current = {
          pointerId: event.pointerId,
          x: point.x,
          y: point.y,
          gesture,
        };
        try {
          event.currentTarget.setPointerCapture(event.pointerId);
        } catch {
          // Pointer capture is best-effort; gestures still work without it.
        }
      }}
      onPointerMove={(event) => {
        const active = gestureRef.current;
        if (active?.pointerId !== event.pointerId || !active.gesture) return;
        const { x, y } = pointerPoint(event);
        active.gesture.move(x, y);
      }}
      onPointerUp={(event) => {
        const gesture = gestureRef.current;
        if (!gesture || gesture.pointerId !== event.pointerId) return;
        gestureRef.current = null;
        if (gesture.gesture) {
          const { x, y } = pointerPoint(event);
          const distance = Math.hypot(x - gesture.x, y - gesture.y);
          gesture.gesture.end(x, y, distance > TAP_MAX_DISTANCE);
        } else {
          onPoint(gesture.x, gesture.y);
        }
      }}
      onPointerCancel={(event) => {
        if (gestureRef.current?.pointerId === event.pointerId) cancelPointer(gestureRef);
      }}
      onLostPointerCapture={(event) => {
        if (gestureRef.current?.pointerId === event.pointerId) cancelPointer(gestureRef);
      }}
      onClick={(event) => {
        // Pointer gestures already reported on pointerup; this covers keyboard activation.
        if (event.detail !== 0) return;
        const point = toImagePoint(
          event.clientX,
          event.clientY,
          event.currentTarget.getBoundingClientRect()
        );
        if (point.x < 0 || point.x > 1 || point.y < 0 || point.y > 1) return;
        onPoint(point.x, point.y);
      }}
      className={`relative block h-full w-full touch-none overflow-hidden rounded-lg bg-black ${playing || preserveBrightnessWhenDisabled ? "" : "disabled:opacity-60"}`}
    >
      {src && (
        <img
          src={src}
          onLoad={(event) =>
            setNatural({
              width: event.currentTarget.naturalWidth,
              height: event.currentTarget.naturalHeight,
            })
          }
          className={`block h-full w-full object-contain transition-[filter] duration-300 ${
            loading ? "blur-sm brightness-75" : "blur-0"
          }`}
          draggable={false}
          alt="Окно Meitu"
        />
      )}
      {liveCanvasRef && (
        <canvas
          ref={liveCanvasRef}
          aria-hidden="true"
          className={`pointer-events-none absolute invisible transition-[filter] duration-300 ${loading ? "blur-sm brightness-75" : ""}`}
          style={{
            left: `${imageRect.left}%`,
            top: `${imageRect.top}%`,
            width: `${imageRect.width}%`,
            height: `${imageRect.height}%`,
          }}
        />
      )}
      <svg
        className="pointer-events-none absolute inset-0 h-full w-full"
        viewBox="0 0 100 100"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        {points.map((point, index) => {
          if (!isVisiblePoint(index)) return null;
          if (point.x2 === undefined || point.y2 === undefined) return null;
          const highlighted = isHighlighted(point);
          const x1 = imageRect.left + point.x * imageRect.width;
          const y1 = imageRect.top + point.y * imageRect.height;
          const x2 = imageRect.left + point.x2 * imageRect.width;
          const y2 = imageRect.top + point.y2 * imageRect.height;
          return (
            <line
              key={point.id ?? index}
              className="studio-gesture-line"
              data-neighbor={!highlighted || undefined}
              data-playback-state={point.playbackState}
              x1={x1}
              y1={y1}
              x2={x2}
              y2={y2}
              stroke="#FB9F3A"
              strokeWidth={highlighted ? 2 : 1.5}
              strokeLinecap="round"
              vectorEffect="non-scaling-stroke"
              opacity={point.disabled || !highlighted ? 0.35 : 0.95}
            />
          );
        })}
        {points.map((point, index) => {
          const next = points[index + 1];
          if (!next || !isVisiblePoint(index) || !isVisiblePoint(index + 1)) return null;
          const x1 = imageRect.left + point.x * imageRect.width;
          const y1 = imageRect.top + point.y * imageRect.height;
          const x2 = imageRect.left + next.x * imageRect.width;
          const y2 = imageRect.top + next.y * imageRect.height;
          if (x1 === x2 && y1 === y2) return null;
          return (
            <path
              key={point.id ?? index}
              className="studio-action-connector"
              d={`M ${x1} ${y1} L ${x2} ${y2}`}
              fill="none"
              stroke="#FB9F3A"
              strokeWidth="1.25"
              strokeLinecap="round"
              strokeLinejoin="round"
              vectorEffect="non-scaling-stroke"
              opacity={0.75}
            />
          );
        })}
      </svg>
      {points.map((point, index) => {
        if (!isVisiblePoint(index)) return null;
        const highlighted = isHighlighted(point);
        return (
          <React.Fragment key={point.id ?? index}>
            <span
              data-pressed={(point.pressed && highlighted) || undefined}
              data-playback-state={point.playbackState}
              data-neighbor={!highlighted || undefined}
              style={{
                left: `${imageRect.left + point.x * imageRect.width}%`,
                top: `${imageRect.top + point.y * imageRect.height}%`,
                animationDelay: `${point.playbackState === "active" ? (point.delayMs ?? 0) : 0}ms`,
              }}
              className={`${pointClass} ${
                highlighted ? activePointClass : "bg-[#FB9F3A] text-[#321b05] ring-[#FB9F3A]/70"
              } ${point.disabled || !highlighted ? "opacity-40" : ""}`}
            >
              {index + 1}
            </span>
            {point.x2 !== undefined && point.y2 !== undefined && (
              <span
                data-playback-state={point.playbackState}
                data-neighbor={!highlighted || undefined}
                style={{
                  left: `${imageRect.left + point.x2 * imageRect.width}%`,
                  top: `${imageRect.top + point.y2 * imageRect.height}%`,
                  animationDelay: `${point.playbackState === "active" ? (point.delayMs ?? 0) + (point.durationMs ?? 0) : 0}ms`,
                }}
                className={`studio-gesture-point pointer-events-none absolute h-2 w-2 -translate-x-1/2 -translate-y-1/2 rounded-full ring-1 ring-[#FB9F3A] ${
                  highlighted ? "bg-[#FB9F3A]" : "bg-[#FB9F3A]"
                } ${point.disabled ? "opacity-40" : ""}`}
              />
            )}
          </React.Fragment>
        );
      })}
      {playing &&
        inputs?.map(({ key, index }) => {
          const point = points[index];
          if (!point) return null;
          return (
            <StudioInputAnimation
              key={key}
              point={point}
              index={index}
              imageRect={imageRect}
              onEnd={() => onInputEnd?.(key)}
            />
          );
        })}
      {loading && <StudioLoadingGradient />}
    </button>
  );
};

export function StudioInputAnimation({
  point,
  index,
  imageRect = { left: 0, top: 0, width: 100, height: 100 },
  onEnd,
}: {
  point: StudioImagePoint;
  index: number;
  imageRect?: { left: number; top: number; width: number; height: number };
  onEnd?: () => void;
}) {
  const swipe = point.x2 !== undefined && point.y2 !== undefined;
  const duration = swipe ? (point.durationMs ?? 300) : 180;
  return (
    <span
      aria-hidden="true"
      className="studio-input pointer-events-none absolute z-40"
      data-swipe={swipe || undefined}
      style={
        {
          left: imageRect.left + "%",
          top: imageRect.top + "%",
          width: imageRect.width + "%",
          height: imageRect.height + "%",
          "--travel": duration + "ms",
          "--end-x": (point.x2 ?? point.x) * 100 + "%",
          "--end-y": (point.y2 ?? point.y) * 100 + "%",
          color: DESIGN_TOKENS.colors.accent,
        } as React.CSSProperties
      }
      onAnimationEnd={(event) => {
        if (event.target === event.currentTarget) onEnd?.();
      }}
    >
      {swipe && (
        <svg
          className="absolute inset-0 size-full overflow-visible"
          viewBox="0 0 100 100"
          preserveAspectRatio="none"
        >
          <line
            className="studio-gesture-line"
            x1={point.x * 100}
            y1={point.y * 100}
            x2={(point.x2 ?? 0) * 100}
            y2={(point.y2 ?? 0) * 100}
            style={{ transformOrigin: point.x * 100 + "% " + point.y * 100 + "%" }}
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            vectorEffect="non-scaling-stroke"
          />
        </svg>
      )}
      <span
        className={`${pointClass} ${activePointClass}`}
        data-pressed={!swipe || undefined}
        data-playback-state="input"
        style={{
          left: point.x * 100 + "%",
          top: point.y * 100 + "%",
        }}
      >
        {index + 1}
      </span>
    </span>
  );
}
