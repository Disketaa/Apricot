import type { LucideIcon } from "lucide-react";
import React from "react";

interface StudioButtonProps {
  label: string;
  icon?: LucideIcon;
  tile?: boolean;
  fullHeight?: boolean;
  active?: boolean;
  expanded?: boolean;
  alignLeft?: boolean;
  variant?: "primary" | "secondary" | "destructive";
  disabled?: boolean;
  onClick?: () => void;
}

export const StudioButton: React.FC<StudioButtonProps> = ({
  label,
  icon: Icon,
  tile = false,
  fullHeight = false,
  active = false,
  expanded,
  alignLeft = false,
  variant = "primary",
  disabled = false,
  onClick,
}) => {
  const variantClass = disabled
    ? active
      ? "bg-[#FB9F3A]/10 text-white/40 ring-1 ring-inset ring-white/[0.08]"
      : variant === "destructive"
        ? "bg-[#C93636]/30 text-white/50 ring-1 ring-inset ring-white/10"
        : "bg-[#2C2C2E]/60 text-white/40 ring-1 ring-inset ring-white/[0.08]"
    : active
      ? "bg-[#FB9F3A]/20 text-white ring-1 ring-inset ring-[#FB9F3A]"
      : variant === "destructive"
        ? "bg-[#C93636] text-white ring-1 ring-inset ring-white/15 hover:bg-[#E04444]"
        : variant === "primary"
          ? "bg-[#FB9F3A] text-white ring-1 ring-inset ring-white/20 hover:bg-[#FFB35C]"
          : "bg-[#2C2C2E]/90 text-white/90 ring-1 ring-inset ring-white/[0.08] hover:bg-[#3A3A3C] hover:text-white";

  const layoutClass = tile
    ? "aspect-square w-full flex-col gap-1.5 px-1.5 py-2 text-[11px]"
    : `w-full gap-2 px-3 text-[12px] ${fullHeight ? "h-full" : "h-8"}`;

  return (
    <button
      type="button"
      disabled={disabled}
      aria-expanded={expanded}
      onClick={onClick}
      className={`flex cursor-pointer items-center rounded-[8px] font-medium backdrop-blur-md transition-all duration-150 active:scale-[0.98] disabled:cursor-not-allowed disabled:active:scale-100 ${alignLeft ? "justify-start" : "justify-center"} ${layoutClass} ${variantClass}`}
    >
      {Icon && (
        <Icon size={tile ? 18 : 15} strokeWidth={1.5} className={active ? "text-[#FB9F3A]" : ""} />
      )}
      <span className="truncate">{label}</span>
    </button>
  );
};
