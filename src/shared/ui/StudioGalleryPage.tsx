import { Plus } from "lucide-react";
import React from "react";

import { StudioButton } from "./StudioButton";
import { StudioTextInput } from "./StudioTextInput";

interface StudioGalleryPageProps {
  container?: string;
  eyebrow: string;
  title: string;
  subtitle: string;
  createTitle: string;
  createHint: string;
  placeholder: string;
  name: string;
  onNameChange: (value: string) => void;
  onCreate: () => void;
  creating?: boolean;
  error?: string;
  sectionTitle: string;
  count: number;
  emptyText: string;
  empty?: boolean;
  createAction?: React.ReactNode;
  children: React.ReactNode;
}

export const StudioGalleryPage: React.FC<StudioGalleryPageProps> = ({
  eyebrow,
  title,
  subtitle,
  createTitle,
  createHint,
  placeholder,
  name,
  onNameChange,
  onCreate,
  creating = false,
  error,
  sectionTitle,
  count,
  emptyText,
  empty = false,
  container = "max-w-4xl",
  createAction,
  children,
}) => {
  return (
    <div className={`mx-auto ${container}`}>
      <p className="text-xs font-medium tracking-wide text-white/35">{eyebrow}</p>
      <h1 className="mt-4 text-3xl font-semibold tracking-tight">{title}</h1>
      <p className="mt-2 text-sm text-white/45">{subtitle}</p>
      <div className="mt-10 rounded-xl border border-white/[0.08] bg-[#1C1C1E] p-6">
        <div className={createAction ? "flex items-start justify-between gap-4" : undefined}>
          <div>
            <div className="text-sm font-medium">{createTitle}</div>
            <p className="mt-1 text-xs text-white/45">{createHint}</p>
          </div>
          {createAction ? <div className="shrink-0">{createAction}</div> : null}
        </div>
        <div className="mt-4 flex gap-2">
          <StudioTextInput
            value={name}
            onChange={onNameChange}
            placeholder={placeholder}
            onEnter={onCreate}
          />
          <div className="w-36 shrink-0">
            <StudioButton
              icon={Plus}
              label="Создать"
              disabled={creating || !name.trim()}
              onClick={onCreate}
            />
          </div>
        </div>
        {error && (
          <div role="alert" className="mt-3 text-xs text-red-400">
            {error}
          </div>
        )}
      </div>
      <div className="mt-10 flex items-center justify-between">
        <h2 className="text-sm font-medium">{sectionTitle}</h2>
        <span className="text-xs text-white/35 tabular-nums">{count}</span>
      </div>
      <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">{children}</div>
      {empty && (
        <div className="mt-4 rounded-xl border border-dashed border-white/10 py-12 text-center text-sm text-white/35">
          {emptyText}
        </div>
      )}
    </div>
  );
};
