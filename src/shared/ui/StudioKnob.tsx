import { STUDIO_ACCENTS, type StudioAccent } from "@shared/tokens/studioAccent";
import React, { useEffect, useRef, useState } from "react";

interface Props {
  value: number;
  onChange: (value: number) => void;
  label?: string;
  accent?: StudioAccent;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  inline?: { icon: React.ReactNode; text: string; title?: string | null };
}

// Vertical pixels per one step of the knob.
const PIXELS_PER_STEP = 8;
// Thick arc wraps the smaller body, inner edge flush with it.
const RADIUS = 18;

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));
const secondsText = (ms: number) => String(Number((ms / 1000).toFixed(2)));

const pointOnArc = (angle: number) => {
  const radians = (angle * Math.PI) / 180;
  return { x: 24 + RADIUS * Math.cos(radians), y: 24 + RADIUS * Math.sin(radians) };
};

// Starts at the bottom center, sweeps left-up and returns to the bottom.
const arcPath = (progress: number) => {
  if (progress >= 0.999) {
    return `M 24 ${24 - RADIUS} A ${RADIUS} ${RADIUS} 0 1 1 24 ${24 + RADIUS} A ${RADIUS} ${RADIUS} 0 1 1 24 ${24 - RADIUS}`;
  }
  const start = pointOnArc(90);
  const end = pointOnArc(90 + progress * 360);
  return `M ${start.x} ${start.y} A ${RADIUS} ${RADIUS} 0 ${progress > 0.5 ? 1 : 0} 1 ${end.x} ${end.y}`;
};

export const StudioKnob: React.FC<Props> = ({
  value,
  onChange,
  label = "Задержка",
  accent = "apricot",
  min = 0,
  max = 30000,
  step = 250,
  disabled = false,
  inline,
}) => {
  const controlRef = useRef<SVGSVGElement | HTMLSpanElement>(null);
  const dragRef = useRef<{ y: number; value: number } | null>(null);
  const changeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [changing, setChanging] = useState(false);
  const progress = clamp((value - min) / (max - min), 0, 1);

  useEffect(
    () => () => {
      if (changeTimer.current !== null) clearTimeout(changeTimer.current);
    },
    []
  );

  const applyChange = (next: number) => {
    if (disabled || next === value) return;
    setChanging(true);
    if (changeTimer.current !== null) clearTimeout(changeTimer.current);
    changeTimer.current = setTimeout(() => {
      changeTimer.current = null;
      setChanging(false);
    }, 200);
    onChange(next);
  };

  // Native non-passive listener: preventDefault works, hover over the knob only.
  useEffect(() => {
    const element = controlRef.current;
    if (disabled || !element) return;
    const handleWheel = (event: Event) => {
      if (!(event instanceof WheelEvent)) return;
      event.preventDefault();
      const direction = event.deltaY < 0 ? 1 : -1;
      applyChange(clamp(value + direction * step, min, max));
    };
    element.addEventListener("wheel", handleWheel, { passive: false });
    return () => element.removeEventListener("wheel", handleWheel);
  }, [value, step, min, max, onChange, disabled, inline]);

  const endDrag = () => {
    dragRef.current = null;
  };

  const slider = {
    ref: (node: SVGSVGElement | HTMLSpanElement | null) => {
      controlRef.current = node;
    },
    role: "slider",
    tabIndex: disabled ? -1 : 0,
    "aria-disabled": disabled,
    "aria-label": label,
    "aria-valuemin": min,
    "aria-valuemax": max,
    "aria-valuenow": value,
    "aria-valuetext": inline?.text ?? `${secondsText(value)} с`,
    onPointerDown: (event: React.PointerEvent) => {
      if (disabled || event.button !== 0) return;
      event.currentTarget.setPointerCapture(event.pointerId);
      dragRef.current = { y: event.clientY, value };
    },
    onPointerMove: (event: React.PointerEvent) => {
      const drag = dragRef.current;
      if (!drag) return;
      const steps = Math.round((drag.y - event.clientY) / PIXELS_PER_STEP);
      applyChange(clamp(drag.value + steps * step, min, max));
    },
    onPointerUp: endDrag,
    onPointerCancel: endDrag,
    onKeyDown: (event: React.KeyboardEvent) => {
      if (event.key === "ArrowUp" || event.key === "ArrowRight") {
        event.preventDefault();
        applyChange(clamp(value + step, min, max));
      }
      if (event.key === "ArrowDown" || event.key === "ArrowLeft") {
        event.preventDefault();
        applyChange(clamp(value - step, min, max));
      }
    },
  };
  if (inline) {
    return (
      <span
        {...slider}
        title={inline.title === undefined ? label : (inline.title ?? undefined)}
        className="flex h-6 touch-none items-center gap-1 whitespace-nowrap text-xs tabular-nums cursor-ns-resize aria-disabled:cursor-default aria-disabled:opacity-40 motion-safe:transition-opacity duration-[180ms]"
      >
        {inline.icon}
        {inline.text}
      </span>
    );
  }
  return (
    <svg
      {...slider}
      width="48"
      height="48"
      viewBox="0 0 48 48"
      className="cursor-ns-resize touch-none outline-none"
    >
      <circle
        cx="24"
        cy="24"
        r="16"
        fill="var(--studio-knob-surface, #2C2C2E)"
        className="transition-[fill] duration-[240ms] motion-reduce:transition-none"
      />
      {progress > 0 && (
        <path
          d={arcPath(progress)}
          fill="none"
          stroke={STUDIO_ACCENTS[accent]}
          strokeWidth={changing ? 5 : 4}
          strokeLinecap="round"
          className="motion-safe:transition-[stroke,stroke-width] duration-150"
        />
      )}
      <text
        x="24"
        y="28"
        textAnchor="middle"
        className="fill-white/60 text-[10px] font-bold tabular-nums"
      >
        {secondsText(value)}
      </text>
    </svg>
  );
};
