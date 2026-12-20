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
      className={`relative flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded-t-[6px] px-2 text-xs font-medium transition-[background-color,color] duration-200 ease-out motion-reduce:transition-none ${
        active ? "bg-[#1C1C1E]/45 text-white" : "text-white/45 hover:text-white/75"
      }`}
    >
      {Icon && <Icon size={12} strokeWidth={1.5} aria-hidden="true" />}
      <span className="whitespace-nowrap">{label}</span>
      {count !== undefined && (
        <span className="tabular-nums text-[10px] text-white/35">{count}</span>
      )}
    </button>
  );
};
