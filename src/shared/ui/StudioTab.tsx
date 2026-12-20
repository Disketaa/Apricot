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
      className={`relative flex h-6 shrink-0 items-center gap-1 rounded-t-[6px] bg-[#1C1C1E]/45 px-2 text-xs font-medium backdrop-blur-2xl backdrop-saturate-180 transition-[background-color,color,transform] duration-[250ms] ease-out ${
        active
          ? "translate-y-0 text-white"
          : disabled
            ? "translate-y-[2px] text-white/40"
            : "translate-y-[2px] cursor-pointer text-white/75 hover:translate-y-[1px] hover:text-white active:translate-y-[3px]"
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
