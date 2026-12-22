import { type StudioAccent, studioAccentStyle } from "@shared/tokens/studioAccent";
import { type LucideIcon, X } from "lucide-react";
import React from "react";

import { StudioIconButton } from "./StudioIconButton";

interface StudioGalleryItemProps {
  label: string;
  meta?: React.ReactNode;
  icon: LucideIcon;
  backgroundSrc?: string;
  accent?: StudioAccent;
  disabled?: boolean;
  compact?: boolean;
  onDelete?: () => void;
  onOpen?: () => void;
}

export const StudioGalleryItem: React.FC<StudioGalleryItemProps> = ({
  label,
  meta,
  icon: Icon,
  backgroundSrc,
  accent,
  disabled = false,
  compact = false,
  onDelete,
  onOpen,
}) => {
  const openable = onOpen !== undefined && !disabled;
  return (
    <div
      style={accent ? studioAccentStyle(accent) : undefined}
      role={onOpen ? "button" : undefined}
      tabIndex={onOpen ? (openable ? 0 : -1) : undefined}
      aria-disabled={onOpen && disabled ? true : undefined}
      onClick={onOpen ? () => openable && onOpen() : undefined}
      onKeyDown={
        onOpen
          ? (event) => {
              if (!openable) return;
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                onOpen();
              }
            }
          : undefined
      }
      className={`relative isolate flex min-w-0 flex-col gap-4 overflow-hidden rounded-xl border p-4 transition-colors duration-200 motion-reduce:transition-none ${
        compact ? "" : "min-h-32"
      } ${meta ? "justify-between" : "justify-center"} ${
        onOpen ? (openable ? "cursor-pointer" : "cursor-not-allowed opacity-50") : ""
      } ${
        onOpen && openable
          ? accent
            ? "hover:border-[color-mix(in_srgb,var(--studio-accent)_40%,transparent)] hover:bg-[color-mix(in_srgb,var(--studio-accent)_12%,#1C1C1E)]"
            : "hover:border-white/[0.18] hover:bg-[#232326]"
          : ""
      } ${
        accent
          ? "border-[color-mix(in_srgb,var(--studio-accent)_17%,transparent)] bg-[color-mix(in_srgb,var(--studio-accent)_7%,#1C1C1E)]"
          : "border-white/[0.08] bg-[#1C1C1E]"
      }`}
    >
      {backgroundSrc && (
        <div aria-hidden className="pointer-events-none absolute inset-0 -z-10">
          <img
            key={backgroundSrc}
            src={backgroundSrc}
            alt=""
            loading="lazy"
            decoding="async"
            draggable={false}
            className="absolute inset-0 h-full w-full object-cover opacity-35 saturate-75"
            onError={(event) => {
              event.currentTarget.hidden = true;
            }}
          />
          <div className="absolute inset-0 bg-linear-to-r from-[#1C1C1E] via-[#1C1C1E]/55 to-[#1C1C1E]/15" />
        </div>
      )}
      <div className="flex items-center gap-3">
        <span
          className={`flex h-10 w-10 shrink-0 items-center justify-center rounded-lg transition-colors duration-200 motion-reduce:transition-none ${
            accent
              ? "bg-[color-mix(in_srgb,var(--studio-accent)_14%,transparent)] text-[var(--studio-accent)]"
              : "bg-white/[0.05] text-white/60"
          }`}
        >
          <Icon size={19} strokeWidth={1.5} />
        </span>
        <div className="min-w-0 flex-1 truncate text-sm font-medium" title={label}>
          {label}
        </div>
        {onDelete && (
          <span onClick={(event) => event.stopPropagation()}>
            <StudioIconButton
              icon={X}
              label={`Удалить ${label}`}
              disabled={disabled}
              accent={accent}
              onClick={onDelete}
            />
          </span>
        )}
      </div>
      {meta && (
        <div className="flex items-center gap-1 text-xs text-white/30 tabular-nums">{meta}</div>
      )}
    </div>
  );
};
