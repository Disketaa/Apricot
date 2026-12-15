import { MeituPreview } from "@features/meitu/MeituPreview";
import React, { useState } from "react";

export const Viewport: React.FC = () => {
  const [zoomPercent, setZoomPercent] = useState(100);

  return (
    <main className="relative flex flex-1 items-center justify-center overflow-hidden bg-black">
      <MeituPreview onZoomChange={setZoomPercent} />

      <div className="pointer-events-none absolute bottom-4 left-1/2 flex h-7 -translate-x-1/2 items-center rounded-full border border-white/[0.08] bg-[#1C1C1E]/90 px-3 text-[11px] font-medium text-white/75 tabular-nums">
        {zoomPercent}%
      </div>
    </main>
  );
};
