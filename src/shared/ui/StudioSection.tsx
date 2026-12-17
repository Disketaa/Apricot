import { ChevronDown, ChevronRight } from "lucide-react";
import React, { useState } from "react";

interface StudioSectionProps {
  title: string;
  headerMeta?: React.ReactNode;
  defaultOpen?: boolean;
  children: React.ReactNode;
}

export const StudioSection: React.FC<StudioSectionProps> = ({
  title,
  headerMeta,
  defaultOpen = true,
  children,
}) => {
  const [isOpen, setIsOpen] = useState(defaultOpen);
  const Chevron = isOpen ? ChevronDown : ChevronRight;
  const indicator = <Chevron size={14} strokeWidth={1.5} className="shrink-0 text-white/50" />;

  return (
    <div className="border-b border-white/[0.08]">
      <button
        type="button"
        aria-expanded={isOpen}
        onClick={() => setIsOpen((open) => !open)}
        className="flex w-full items-center justify-between gap-2 px-3 py-2.5 text-left text-[12px] font-semibold tracking-tight text-white/90 transition-colors duration-200 hover:bg-white/[0.03] motion-reduce:transition-none"
      >
        <span className="flex min-w-0 items-center gap-1">
          <span className="truncate">{title}</span>
          {headerMeta && indicator}
        </span>
        {headerMeta ?? indicator}
      </button>
      {isOpen && <div className="flex flex-col gap-2 px-3 pb-3">{children}</div>}
    </div>
  );
};
