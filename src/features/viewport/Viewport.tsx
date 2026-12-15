import React from "react";
import { MeituPreview } from "@features/meitu/MeituPreview";

export const Viewport: React.FC = () => {
  return (
    <main className="relative flex flex-1 items-center justify-center overflow-hidden bg-[#111113]">
      <MeituPreview />

      <div className="absolute bottom-4 left-1/2 flex h-7 -translate-x-1/2 items-center rounded-full border border-white/[0.08] bg-[#1C1C1E]/90 px-3 text-[11px] font-medium text-white/75 tabular-nums">
        100%
      </div>
    </main>
  );
};
