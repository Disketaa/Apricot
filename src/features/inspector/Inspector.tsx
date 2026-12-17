import { ProjectMacroPanel } from "@features/project-macros/ProjectMacroPanel";
import { StudioButton, StudioSection } from "@shared/ui";

import { useEditorStore } from "@/store/useEditorStore";

export const Inspector = () => {
  const logs = useEditorStore((state) => state.logs);

  return (
    <aside className="flex h-full w-[280px] shrink-0 flex-col overflow-y-auto border-l border-white/[0.12] bg-[#1C1C1E]/45 backdrop-blur-2xl backdrop-saturate-180">
      <ProjectMacroPanel />

      <StudioSection title="Отладочный лог" defaultOpen={false}>
        <div className="flex max-h-60 cursor-text select-text flex-col gap-1 overflow-y-auto rounded-[6px] bg-[#111113] p-2 text-[11px] leading-4 text-white/70 tabular-nums">
          {logs.length === 0 ? (
            <span className="text-white/35">Ожидание действий...</span>
          ) : (
            logs.map((entry, idx) => (
              <div key={idx} className="break-all">
                {entry}
              </div>
            ))
          )}
        </div>
        <StudioButton
          label="Копировать лог"
          variant="secondary"
          disabled={logs.length === 0}
          onClick={() => navigator.clipboard.writeText(logs.join("\n"))}
        />
      </StudioSection>
    </aside>
  );
};
