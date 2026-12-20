import React from "react";

interface Props {
  label: React.ReactNode;
  selected: boolean;
  disabled?: boolean;
  flush?: boolean;
  trailing?: React.ReactNode;
  onSelect: () => void;
}

export const StudioSortableRow: React.FC<Props> = ({
  label,
  selected,
  disabled,
  flush = false,
  trailing,
  onSelect,
}) => (
  <div
    onClick={(event) => {
      if (disabled) return;
      if ((event.target as HTMLElement).closest("[data-no-click]")) return;
      onSelect();
    }}
    className={`flex cursor-pointer items-center rounded-lg ${
      flush ? "" : "ui-hover gap-1 p-1"
    } ${selected ? "bg-[#FB9F3A] text-white" : flush ? "bg-transparent" : "bg-white/[0.03]"}`}
  >
    <button
      type="button"
      disabled={disabled}
      onClick={onSelect}
      className={`min-w-0 flex-1 cursor-pointer truncate text-left text-xs text-white/90 ${
        flush ? "px-0 py-0" : "px-1 py-1"
      }`}
    >
      {label}
    </button>
    <span data-no-click className="contents">
      {trailing}
    </span>
  </div>
);
