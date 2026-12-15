import React, { useState } from "react";

import { StudioSection, StudioSlider, StudioToggle } from "@shared/ui";

export const Inspector: React.FC = () => {
  const [exposure, setExposure] = useState(0);
  const [autoTone, setAutoTone] = useState(false);

  return (
    <aside className="flex h-full w-[280px] shrink-0 flex-col overflow-y-auto border-l border-white/[0.08] bg-[#1C1C1E]">
      <StudioSection title="Базовая коррекция (Демо)">
        <StudioSlider
          label="Экспозиция"
          value={exposure}
          min={-100}
          max={100}
          step={1}
          defaultValue={0}
          onChange={setExposure}
        />
        <StudioToggle label="Авто-тон" checked={autoTone} onChange={setAutoTone} />
      </StudioSection>
    </aside>
  );
};
