import { type StudioAccent, studioAccentStyle } from "@shared/tokens/studioAccent";
import { type LucideIcon, X } from "lucide-react";
import React from "react";

import { StudioButton } from "./StudioButton";
import { StudioIconButton } from "./StudioIconButton";

interface StudioGalleryItemProps {
  label: string;
  meta?: React.ReactNode;
  icon: LucideIcon;
  backgroundSrc?: string;
  accent?: StudioAccent;
  disabled?: boolean;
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
  onDelete,
  onOpen,
}) => {
  return (
    <div
      style={accent ? studioAccentStyle(accent) : undefined}
      className={`relative isolate flex min-w-0 flex-col gap-4 overflow-hidden rounded-xl border p-4 transition-colors duration-200 motion-reduce:transition-none ${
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
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium" title={label}>
            {label}
          </div>
          {meta && (
            <div className="mt-1 flex items-center gap-1 text-xs text-white/30 tabular-nums">
              {meta}
            </div>
          )}
        </div>
        {onDelete && (
          <StudioIconButton
            icon={X}
            label={`Удалить ${label}`}
            disabled={disabled}
            accent={accent}
            onClick={onDelete}
          />
        )}
      </div>
      {onOpen && (
        <div className="mt-auto">
          <StudioButton
            label="Открыть"
            variant="secondary"
            accent={accent}
            disabled={disabled}
            onClick={onOpen}
          />
        </div>
      )}
    </div>
  );
};
