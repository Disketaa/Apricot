import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { loadMacros } from "@features/meitu/macroModel";
import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";
import { StudioButton, StudioIconButton, StudioSection } from "@shared/ui";
import { X } from "lucide-react";
import { useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { EMPTY_MACRO_CHAIN, instantiateMacro, projectMacroModule } from "./projectMacroModel";

export function ProjectMacroPanel() {
  const [macros] = useState(loadMacros);
  const macrosById = new Map(macros.map((macro) => [macro.id, macro]));
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const chain = useEditorStore(
    (state) => (activePhotoId && state.recipes[activePhotoId]?.macroChain) || EMPTY_MACRO_CHAIN
  );
  const updateChain = useEditorStore((state) => state.updateMacroChain);
  const assignChain = useEditorStore((state) => state.assignMacroChain);
  const canAssign = chain.length > 0 && selectedIds.some((id) => id !== activePhotoId);

  return (
    <StudioSection title={projectMacroModule.name}>
      <div className="text-xs text-white/60 tabular-nums" aria-live="polite">
        Выделено фото: {selectedIds.length}
      </div>
      {macros.length > 0 ? (
        <div className="grid grid-cols-2 gap-2">
          {macros.map((macro) => {
            const appearance = resolveMacroAppearance(macro.appearance);
            return (
              <StudioButton
                key={macro.id}
                label={macro.name}
                icon={MACRO_ICONS[appearance.icon].icon}
                accent={appearance.color}
                variant="secondary"
                tile
                disabled={!activePhotoId}
                onClick={() => {
                  if (activePhotoId)
                    updateChain(activePhotoId, (current) => [...current, instantiateMacro(macro)]);
                }}
              />
            );
          })}
        </div>
      ) : (
        <p className="text-xs text-white/60">Сохраните макрос во вкладке «Сценарии».</p>
      )}
      {macros.length > 0 && !activePhotoId && (
        <p className="text-xs text-white/60">Добавьте фото, чтобы задать очередь.</p>
      )}
      {activePhotoId && chain.length > 0 && (
        <section aria-label="Очередь макросов" className="grid gap-1">
          <h3 className="text-xs font-medium text-white/80">Очередь</h3>
          <ol className="grid gap-1">
            {chain.map((macro, index) => {
              const source = macrosById.get(macro.sourceMacroId);
              const appearance = resolveMacroAppearance((source ?? macro).appearance);
              const Icon = MACRO_ICONS[appearance.icon].icon;
              return (
                <li
                  key={macro.id}
                  className="flex min-w-0 items-center gap-2 rounded-lg bg-white/[0.03] pl-2"
                >
                  <span aria-hidden className="text-xs text-white/50 tabular-nums">
                    {index + 1}
                  </span>
                  <Icon
                    aria-hidden
                    size={16}
                    strokeWidth={1.5}
                    className="shrink-0"
                    color={STUDIO_ACCENTS[appearance.color]}
                  />
                  <span className="min-w-0 flex-1 truncate text-xs" title={macro.name}>
                    {macro.name}
                  </span>
                  <StudioIconButton
                    icon={X}
                    label={`Убрать «${macro.name}» из очереди, позиция ${index + 1}`}
                    variant="ghost"
                    onClick={() =>
                      updateChain(activePhotoId, (current) =>
                        current.filter((entry) => entry.id !== macro.id)
                      )
                    }
                  />
                </li>
              );
            })}
          </ol>
          {canAssign && (
            <StudioButton
              label="Назначить выделенным фото"
              onClick={() => assignChain(activePhotoId)}
            />
          )}
        </section>
      )}
    </StudioSection>
  );
}
