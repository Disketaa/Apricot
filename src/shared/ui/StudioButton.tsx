import type { LucideIcon } from "lucide-react";
import React from "react";

interface StudioButtonProps {
  label: string;
  icon?: LucideIcon;
  tile?: boolean;
  fullHeight?: boolean;
  active?: boolean;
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
  variant = "primary",
  disabled = false,
  onClick,
}) => {
  const variantClass = active
    ? "bg-[#0A84FF]/20 text-white ring-1 ring-inset ring-[#0A84FF]"
    : variant === "destructive"
      ? "bg-[#C93636] text-white ring-1 ring-inset ring-white/15 hover:bg-[#E04444]"
      : variant === "primary"
        ? "bg-[#0A84FF] text-white ring-1 ring-inset ring-white/20 hover:bg-[#1E8EFF]"
        : "bg-[#2C2C2E]/90 text-white/90 ring-1 ring-inset ring-white/[0.08] hover:bg-[#3A3A3C] hover:text-white";

  const layoutClass = tile
    ? "aspect-square w-full flex-col gap-1.5 px-1.5 py-2 text-[11px]"
    : `w-full gap-2 px-3 text-[12px] ${fullHeight ? "h-full" : "h-8"}`;

  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={`flex cursor-pointer items-center justify-center rounded-[8px] font-medium backdrop-blur-md transition-all duration-150 active:scale-[0.98] disabled:cursor-not-allowed disabled:opacity-45 disabled:active:scale-100 ${layoutClass} ${variantClass}`}
    >
      {Icon && (
        <Icon size={tile ? 18 : 15} strokeWidth={1.5} className={active ? "text-[#0A84FF]" : ""} />
      )}
      <span className="truncate">{label}</span>
    </button>
  );
};
