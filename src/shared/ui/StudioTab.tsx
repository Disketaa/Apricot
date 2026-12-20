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
      className={`flex h-9 cursor-pointer items-center gap-1.5 rounded-t-lg border border-b-0 px-3 text-xs font-medium transition-colors duration-200 motion-reduce:transition-none ${
        active
          ? "border-white/[0.12] bg-[#2C2C2E]/70 text-white"
          : "border-transparent text-white/45 hover:text-white/75"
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
