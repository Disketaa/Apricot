import { type LucideIcon, X } from "lucide-react";
import React from "react";

import { StudioButton } from "./StudioButton";
import { StudioIconButton } from "./StudioIconButton";

interface StudioGalleryItemProps {
  label: string;
  meta?: React.ReactNode;
  icon: LucideIcon;
  disabled?: boolean;
  onDelete?: () => void;
  onOpen?: () => void;
}

export const StudioGalleryItem: React.FC<StudioGalleryItemProps> = ({
  label,
  meta,
  icon: Icon,
  disabled = false,
  onDelete,
  onOpen,
}) => {
  return (
    <div className="flex min-w-0 flex-col gap-4 rounded-xl border border-white/[0.08] bg-[#1C1C1E] p-4">
      <div className="flex items-center gap-3">
        <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-white/[0.05] text-white/60">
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
            onClick={onDelete}
          />
        )}
      </div>
      {onOpen && (
        <div className="mt-auto">
          <StudioButton label="Открыть" variant="secondary" disabled={disabled} onClick={onOpen} />
        </div>
      )}
    </div>
  );
};
