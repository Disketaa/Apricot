import { ChevronDown, ChevronRight } from "lucide-react";
import React, { useState } from "react";

interface StudioSectionProps {
  title: string;
  defaultOpen?: boolean;
  children: React.ReactNode;
}

export const StudioSection: React.FC<StudioSectionProps> = ({
  title,
  defaultOpen = true,
  children,
}) => {
  const [isOpen, setIsOpen] = useState(defaultOpen);

  return (
    <div className="border-b border-white/[0.08]">
      <button
        type="button"
        onClick={() => setIsOpen(!isOpen)}
        className="flex w-full items-center justify-between px-3 py-2.5 text-left text-[12px] font-semibold tracking-tight text-white/90 hover:bg-white/[0.03]"
      >
        <span>{title}</span>
        {isOpen ? (
          <ChevronDown size={14} strokeWidth={1.5} className="text-white/50" />
        ) : (
          <ChevronRight size={14} strokeWidth={1.5} className="text-white/50" />
        )}
      </button>
      {isOpen && <div className="flex flex-col gap-2 px-3 pb-3">{children}</div>}
    </div>
  );
};
