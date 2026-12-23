import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { readMeituTemplateBindings } from "@features/meitu-templates/templateBindings";
import { StudioButton, StudioSection } from "@shared/ui";
import { useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { ProjectApplyAction } from "./ProjectApplyAction";
import { ProjectManualMeituAction } from "./ProjectManualMeituAction";

export function ProjectMacroPanel() {
  const [{ templates, catalogError }] = useState(() => {
    try {
      return { templates: readMeituTemplateBindings(), catalogError: false };
    } catch {
      return { templates: [], catalogError: true };
    }
  });
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const chain = useEditorStore((state) => state.templateSelection);
  const updateChain = useEditorStore((state) => state.setTemplateSelection);

  const catalog = new Map(templates.map((template) => [template.id, template]));
  const entries = new Map(catalog);
  for (const entry of chain) {
    if (entries.get(entry.id)?.meituName !== entry.meituName) entries.set(entry.id, entry);
  }
  const selected = chain.length === 1 ? chain[0] : undefined;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="min-h-0 flex-1 overflow-y-auto">
        <StudioSection title="Шаблоны">
          {entries.size > 0 ? (
            <div className="flex min-w-0 flex-col gap-2">
              {Array.from(entries, ([id, template]) => {
                const appearance = resolveMacroAppearance(template.appearance);
                const active = selected?.id === id && selected.meituName === template.meituName;
                const available = catalog.get(id)?.meituName === template.meituName;
                return (
                  <StudioButton
                    key={id}
                    label={template.meituName}
                    description={!available ? "Шаблон недоступен" : undefined}
                    pressed={active}
                    active={active}
                    muted={!active}
                    icon={MACRO_ICONS[appearance.icon].icon}
                    accent={appearance.color}
                    variant="secondary"
                    alignLeft
                    disabled={!activePhotoId || isProcessing}
                    onClick={() => {
                      if (!activePhotoId) return;
                      updateChain((current) =>
                        current.length === 1 && current[0].id === id
                          ? []
                          : available
                            ? [template]
                            : current.filter((entry) => entry.id !== id)
                      );
                    }}
                  />
                );
              })}
            </div>
          ) : (
            <p className="text-xs text-white/60">Привяжите шаблон на вкладке «Шаблоны».</p>
          )}
          {catalogError && (
            <p className="text-xs text-white/60">Не удалось загрузить каталог шаблонов.</p>
          )}
          {chain.length > 1 && <p className="text-xs text-white/60">Выберите один шаблон.</p>}
          {entries.size > 0 && !activePhotoId && (
            <p className="text-xs text-white/60">Выберите фото, чтобы задать шаблон.</p>
          )}
        </StudioSection>
      </div>
      <div className="flex shrink-0 flex-col gap-2 border-t border-white/[0.08] p-3">
        <ProjectApplyAction sidebar />
        <ProjectManualMeituAction />
      </div>
    </div>
  );
}
