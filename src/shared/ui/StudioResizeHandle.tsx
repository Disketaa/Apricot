import { useRef } from "react";

interface Props {
  label: string;
  orientation: "horizontal" | "vertical";
  value: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
  onResizeMove?: (value: number) => void;
  onDragStateChange?: (dragging: boolean) => void;
  onResizeEnd?: (value: number, initial: number) => void;
  onCollapse?: () => void;
}

export function StudioResizeHandle({
  label,
  orientation,
  value,
  min,
  max,
  onChange,
  onResizeMove,
  onDragStateChange,
  onResizeEnd,
  onCollapse,
}: Props) {
  const drag = useRef<{ coordinate: number; value: number } | null>(null);
  const vertical = orientation === "vertical";
  const cancelDrag = () => {
    if (!drag.current) return;
    drag.current = null;
    onDragStateChange?.(false);
  };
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
        onDragStateChange?.(true);
      }}
      onPointerMove={(event) => {
        if (!drag.current) return;
        const coordinate = vertical ? event.clientX : event.clientY;
        (onResizeMove ?? onChange)(drag.current.value + drag.current.coordinate - coordinate);
      }}
      onPointerUp={(event) => {
        if (!drag.current) return;
        const { value: initial, coordinate: start } = drag.current;
        const coordinate = vertical ? event.clientX : event.clientY;
        drag.current = null;
        if (onResizeEnd) onResizeEnd(initial + start - coordinate, initial);
        onDragStateChange?.(false);
      }}
      onPointerCancel={cancelDrag}
      onLostPointerCapture={cancelDrag}
      onKeyDown={(event) => {
        if (event.key === "Home" && onCollapse) {
          event.preventDefault();
          event.stopPropagation();
          onCollapse();
          return;
        }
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
