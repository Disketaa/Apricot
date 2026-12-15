import { ChevronDown, ChevronUp } from "lucide-react";
import React from "react";

import { StudioIconButton } from "./StudioIconButton";

interface Props {
  index: number;
  label: string;
  selected: boolean;
  disabled?: boolean;
  first: boolean;
  last: boolean;
  trailing?: React.ReactNode;
  onSelect: () => void;
  // Receives the target index the row is moved to.
  onMove: (target: number) => void;
}

export const StudioSortableRow: React.FC<Props> = ({
  index,
  label,
  selected,
  disabled,
  first,
  last,
  trailing,
  onSelect,
  onMove,
}) => (
  <div
    onClick={(event) => {
      if (disabled) return;
      if ((event.target as HTMLElement).closest("[data-no-click]")) return;
      onSelect();
    }}
    className={`ui-hover flex cursor-pointer items-center gap-1 rounded-lg p-1 ${selected ? "bg-[#0A84FF] text-white" : "bg-white/[0.03]"}`}
  >
    <button
      type="button"
      disabled={disabled}
      onClick={onSelect}
      className="min-w-0 flex-1 cursor-pointer truncate px-1 py-1 text-left text-xs text-white/90"
    >
      <span className={`mr-2 tabular-nums ${selected ? "text-white/70" : "text-white/45"}`}>
        {index + 1}
      </span>
      {label}
    </button>
    <span data-no-click className="contents">
      {trailing ?? (
        <>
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
        </>
      )}
    </span>
  </div>
);
