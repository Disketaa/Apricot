import { type StudioAccent, studioAccentStyle } from "@shared/tokens/studioAccent";
import type { LucideIcon } from "lucide-react";
import React from "react";

interface StudioButtonProps {
  label: string;
  description?: string;
  icon?: LucideIcon;
  accent?: StudioAccent;
  tile?: boolean;
  fullHeight?: boolean;
  active?: boolean;
  muted?: boolean;
  pressed?: boolean;
  alignLeft?: boolean;
  variant?: "primary" | "secondary" | "destructive" | "text";
  disabled?: boolean;
  onClick?: () => void;
}

export const StudioButton: React.FC<StudioButtonProps> = ({
  label,
  description,
  icon: Icon,
  accent,
  tile = false,
  fullHeight = false,
  active = false,
  muted = false,
  pressed,
  alignLeft = false,
  variant = "primary",
  disabled = false,
  onClick,
}) => {
  if (variant === "text") {
    return (
      <button
        type="button"
        disabled={disabled}
        aria-description={description}
        aria-pressed={pressed}
        onClick={onClick}
        className="flex h-6 cursor-pointer items-center rounded-md bg-current/10 px-2 text-xs font-medium leading-none text-inherit opacity-70 enabled:hover:bg-current/15 enabled:hover:opacity-100 focus-visible:opacity-100 disabled:cursor-not-allowed disabled:opacity-30 motion-safe:transition-[background-color,opacity]"
      >
        {label}
      </button>
    );
  }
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
    ? "aspect-square min-w-0 w-full flex-col gap-2 p-2 text-xs leading-4"
    : `w-full gap-2 px-3 text-[12px] ${fullHeight ? "h-full" : "h-8"}`;
  const accentClass =
    accent && (tile || variant === "secondary") && !muted
      ? active
        ? "bg-[color-mix(in_srgb,var(--studio-accent)_16%,#2C2C2E)] enabled:hover:bg-[color-mix(in_srgb,var(--studio-accent)_22%,#2C2C2E)] ring-[color-mix(in_srgb,var(--studio-accent)_55%,transparent)] disabled:opacity-50"
        : "bg-[color-mix(in_srgb,var(--studio-accent)_9%,#2C2C2E)] enabled:hover:bg-[color-mix(in_srgb,var(--studio-accent)_18%,#2C2C2E)] ring-[color-mix(in_srgb,var(--studio-accent)_28%,transparent)] disabled:opacity-50"
      : "";

  const mutedClass =
    muted && !disabled
      ? "bg-[#2C2C2E]/60 text-white/50 ring-1 ring-inset ring-white/[0.08] hover:bg-[#3A3A3C] hover:text-white/80"
      : "";

  return (
    <button
      type="button"
      disabled={disabled}
      aria-description={description}
      aria-pressed={pressed}
      style={accent ? studioAccentStyle(accent) : undefined}
      title={tile ? label : undefined}
      onClick={onClick}
      className={`flex cursor-pointer items-center rounded-[8px] font-medium backdrop-blur-md transition-all duration-150 motion-reduce:transition-none active:scale-[0.98] disabled:cursor-not-allowed disabled:active:scale-100 ${alignLeft ? "justify-start" : "justify-center"} ${layoutClass} ${mutedClass || (accentClass ? `${accentClass} text-white/90 ring-1 ring-inset` : variantClass)}`}
    >
      {Icon && (
        <Icon
          size={tile ? 20 : 15}
          strokeWidth={1.5}
          className={`shrink-0 ${accent && !muted ? "text-[var(--studio-accent)]" : active ? "text-[#FB9F3A]" : ""}`}
        />
      )}
      <span className={tile ? "line-clamp-2 max-w-full [overflow-wrap:anywhere]" : "truncate"}>
        {label}
      </span>
    </button>
  );
};
