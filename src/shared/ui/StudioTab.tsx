import { type LucideIcon } from "lucide-react";
import React from "react";

interface StudioTabProps {
  label: string;
  icon?: LucideIcon;
  count?: number;
  active?: boolean;
  disabled?: boolean;
  onClick: () => void;
}

export const StudioTab: React.FC<StudioTabProps> = ({
  label,
  icon: Icon,
  count,
  active = false,
  disabled = false,
  onClick,
}) => {
  return (
    <button
      role="tab"
      aria-selected={active}
      aria-disabled={disabled || undefined}
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={`relative flex h-6 shrink-0 items-center gap-1 rounded-t-[6px] px-2 text-xs font-medium transition-[background-color,color,transform] duration-[180ms] ease-out ${
        active
          ? "translate-y-0 bg-[#1C1C1E]/45 text-white backdrop-blur-2xl backdrop-saturate-180"
          : disabled
            ? "translate-y-1 text-white/25"
            : "translate-y-1 cursor-pointer text-white/45 hover:translate-y-0.5 hover:text-white/75 active:translate-y-[5px]"
      } motion-reduce:!translate-y-0 motion-reduce:transition-none`}
    >
      {Icon && <Icon size={12} strokeWidth={1.5} aria-hidden="true" />}
      <span className="whitespace-nowrap">{label}</span>
      {count !== undefined && (
        <span className="tabular-nums text-[10px] text-white/35">{count}</span>
      )}
    </button>
  );
};
