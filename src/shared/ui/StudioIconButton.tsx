import { type StudioAccent, studioAccentStyle } from "@shared/tokens/studioAccent";
import type { LucideIcon } from "lucide-react";
import React from "react";

interface StudioIconButtonProps {
  icon: LucideIcon;
  label: string;
  popoverTarget?: string;
  active?: boolean;
  pressed?: boolean;
  iconFilled?: boolean;
  accent?: StudioAccent;
  disabled?: boolean;
  className?: string;
  variant?: "filled" | "ghost";
  onClick?: () => void;
}

export const StudioIconButton: React.FC<StudioIconButtonProps> = ({
  icon: Icon,
  label,
  popoverTarget,
  active = false,
  pressed,
  iconFilled = false,
  accent,
  disabled = false,
  className,
  variant = "filled",
  onClick,
}) => {
  return (
    <button
      type="button"
      disabled={disabled}
      popoverTarget={popoverTarget}
      title={label}
      aria-label={label}
      aria-pressed={pressed}
      style={accent ? studioAccentStyle(accent) : undefined}
      onClick={onClick}
      className={`flex h-8 w-8 cursor-pointer items-center justify-center rounded-[8px] transition-all duration-150 motion-reduce:transition-none active:scale-95 disabled:opacity-40 disabled:cursor-not-allowed ${className ?? ""} ${
        accent
          ? `text-[var(--studio-accent)] hover:bg-[color-mix(in_srgb,var(--studio-accent)_20%,transparent)] ring-1 ring-inset ${
              pressed
                ? "bg-[color-mix(in_srgb,var(--studio-accent)_14%,transparent)] ring-[var(--studio-accent)]"
                : "bg-[color-mix(in_srgb,var(--studio-accent)_8%,transparent)] ring-white/[0.08]"
            }`
          : active || pressed
            ? "bg-[#FB9F3A] text-white ring-1 ring-inset ring-white/20"
            : variant === "ghost"
              ? "text-white/45 hover:text-white"
              : "bg-[#2C2C2E]/85 text-white/75 ring-1 ring-inset ring-white/[0.08] backdrop-blur-md hover:bg-[#3A3A3C] hover:text-white"
      }`}
    >
      <Icon
        size={16}
        strokeWidth={1.5}
        className="transition-[fill] duration-200 motion-reduce:transition-none"
        fill={iconFilled ? "currentColor" : "transparent"}
      />
    </button>
  );
};
