import type { LucideIcon } from "lucide-react";
import React from "react";

interface StudioIconButtonProps {
  icon: LucideIcon;
  label: string;
  active?: boolean;
  onClick?: () => void;
}

export const StudioIconButton: React.FC<StudioIconButtonProps> = ({
  icon: Icon,
  label,
  active = false,
  onClick,
}) => {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      className={`flex h-8 w-8 items-center justify-center rounded-[8px] transition-colors duration-150 ${
        active
          ? "bg-[#0A84FF] text-white"
          : "bg-[#2C2C2E] text-white/75 hover:bg-[#3A3A3C] hover:text-white"
      }`}
    >
      <Icon size={16} strokeWidth={1.5} />
    </button>
  );
};
