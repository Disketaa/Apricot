import { ChevronDown, ChevronUp, GripVertical } from "lucide-react";
import React from "react";

import { StudioIconButton } from "./StudioIconButton";

interface Props {
  index: number;
  label: string;
  selected: boolean;
  disabled?: boolean;
  first: boolean;
  last: boolean;
  onSelect: () => void;
  onMove: (target: number) => void;
}
export const StudioSortableRow: React.FC<Props> = ({
  index,
  label,
  selected,
  disabled,
  first,
  last,
  onSelect,
  onMove,
}) => (
  <div
    draggable={!disabled}
    onDragStart={(event) => {
      event.dataTransfer.effectAllowed = "move";
      event.dataTransfer.setData("text/plain", String(index));
    }}
    onDragOver={(event) => {
      if (!disabled) event.preventDefault();
    }}
    onDrop={(event) => {
      event.preventDefault();
      const raw = event.dataTransfer.getData("text/plain");
      if (!raw) return;
      const from = Number(raw);
      if (Number.isInteger(from)) onMove(from);
    }}
    className={`flex items-center gap-1 rounded-lg p-1 ${selected ? "bg-white/10" : "bg-white/[0.03]"}`}
  >
    <GripVertical size={16} strokeWidth={1.5} className="shrink-0 cursor-grab text-white/40" />
    <button
      type="button"
      disabled={disabled}
      onClick={onSelect}
      className="min-w-0 flex-1 truncate px-1 text-left text-xs text-white/90"
    >
      <span className="mr-2 text-white/45 tabular-nums">{index + 1}</span>
      {label}
    </button>
    <StudioIconButton
      icon={ChevronUp}
      label={`Переместить ${label} выше`}
      disabled={disabled || first}
      onClick={() => onMove(index - 1)}
    />
    <StudioIconButton
      icon={ChevronDown}
      label={`Переместить ${label} ниже`}
      disabled={disabled || last}
      onClick={() => onMove(index + 1)}
    />
  </div>
);
