import type { LucideIcon } from "lucide-react";
import React from "react";

interface StudioIconButtonProps {
  icon: LucideIcon;
  label: string;
  active?: boolean;
  disabled?: boolean;
  variant?: "filled" | "ghost";
  onClick?: () => void;
}

export const StudioIconButton: React.FC<StudioIconButtonProps> = ({
  icon: Icon,
  label,
  active = false,
  disabled = false,
  variant = "filled",
  onClick,
}) => {
  return (
    <button
      type="button"
      disabled={disabled}
      title={label}
      aria-label={label}
      onClick={onClick}
      className={`flex h-8 w-8 cursor-pointer items-center justify-center rounded-[8px] transition-all duration-150 active:scale-95 disabled:opacity-40 disabled:cursor-not-allowed ${
        active
          ? "bg-[#FB9F3A] text-white ring-1 ring-inset ring-white/20"
          : variant === "ghost"
            ? "text-white/45 hover:text-white"
            : "bg-[#2C2C2E]/85 text-white/75 ring-1 ring-inset ring-white/[0.08] backdrop-blur-md hover:bg-[#3A3A3C] hover:text-white"
      }`}
    >
      <Icon size={16} strokeWidth={1.5} />
    </button>
  );
};
