import { useRef } from "react";

interface Props {
  label: string;
  orientation: "horizontal" | "vertical";
  value: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
}

export function StudioResizeHandle({ label, orientation, value, min, max, onChange }: Props) {
  const drag = useRef<{ coordinate: number; value: number } | null>(null);
  const vertical = orientation === "vertical";
  return (
    <div
      role="separator"
      aria-label={label}
      aria-orientation={orientation}
      aria-valuenow={value}
      aria-valuemin={min}
      aria-valuemax={max}
      tabIndex={0}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.stopPropagation();
        drag.current = { coordinate: vertical ? event.clientX : event.clientY, value };
        event.currentTarget.setPointerCapture(event.pointerId);
      }}
      onPointerMove={(event) => {
        if (!drag.current) return;
        const coordinate = vertical ? event.clientX : event.clientY;
        onChange(drag.current.value + drag.current.coordinate - coordinate);
      }}
      onPointerUp={() => {
        drag.current = null;
      }}
      onPointerCancel={() => {
        drag.current = null;
      }}
      onKeyDown={(event) => {
        const delta = vertical
          ? event.key === "ArrowLeft"
            ? 8
            : event.key === "ArrowRight"
              ? -8
              : 0
          : event.key === "ArrowUp"
            ? 8
            : event.key === "ArrowDown"
              ? -8
              : 0;
        if (!delta) return;
        event.preventDefault();
        event.stopPropagation();
        onChange(value + delta);
      }}
      className={`group absolute z-20 touch-none outline-none ${vertical ? "inset-y-0 -left-1 w-2 cursor-ew-resize" : "inset-x-0 -top-1 h-2 cursor-ns-resize"}`}
    >
      <span
        className={`absolute bg-transparent transition-colors group-hover:bg-white/30 group-focus-visible:bg-white/50 ${vertical ? "inset-y-0 left-1 w-px" : "inset-x-0 top-1 h-px"}`}
      />
    </div>
  );
}
