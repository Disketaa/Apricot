import { type LucideIcon } from "lucide-react";
import React from "react";

interface StudioTabProps {
  label: string;
  icon?: LucideIcon;
  count?: number;
  active?: boolean;
  onClick: () => void;
}

export const StudioTab: React.FC<StudioTabProps> = ({
  label,
  icon: Icon,
  count,
  active = false,
  onClick,
}) => {
  return (
    <button
      role="tab"
      aria-selected={active}
      type="button"
      onClick={onClick}
      className={`relative flex h-8 shrink-0 cursor-pointer items-center gap-2 rounded-t-xl px-3 text-xs font-medium transition-[background-color,color,box-shadow] duration-200 ease-out motion-reduce:transition-none ${
        active
          ? "bg-white/[0.08] text-white shadow-[inset_0_1px_0_rgba(255,255,255,0.12)] backdrop-blur-md"
          : "text-white/45 hover:bg-white/[0.06] hover:text-white/75"
      }`}
    >
      {Icon && <Icon size={14} strokeWidth={1.5} aria-hidden="true" />}
      <span className="whitespace-nowrap">{label}</span>
      {count !== undefined && (
        <span className="tabular-nums text-[10px] text-white/35">{count}</span>
      )}
    </button>
  );
};
