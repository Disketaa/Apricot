import { loadMacros } from "@features/meitu/macroModel";
import {
  StudioButton,
  StudioIconButton,
  StudioSection,
  StudioSlider,
  StudioToggle,
} from "@shared/ui";
import { ChevronDown, ChevronRight, Copy, GripVertical, Plus, Power, X } from "lucide-react";
import { useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  duplicateMacro,
  EMPTY_MACRO_CHAIN,
  instantiateMacro,
  type ProjectMacroChain,
  projectMacroModule,
} from "./projectMacroModel";

const [enabledControl, delayControl] = projectMacroModule.controls;

export function ProjectMacroPanel() {
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const chain = useEditorStore(
    (state) => (activePhotoId && state.recipes[activePhotoId]?.macroChain) || EMPTY_MACRO_CHAIN
  );
  const updateChain = useEditorStore((state) => state.updateMacroChain);
  const assignChain = useEditorStore((state) => state.assignMacroChain);

  return (
    <StudioSection title={projectMacroModule.name}>
      <div className="text-xs text-white/60 tabular-nums" aria-live="polite">
        Выделено фото: {selectedIds.length}
      </div>
      {activePhotoId ? (
        <MacroChain
          key={activePhotoId}
          chain={chain}
          update={(change) => updateChain(activePhotoId, change)}
          assign={() => assignChain(activePhotoId)}
          canAssign={chain.length > 0 && selectedIds.some((id) => id !== activePhotoId)}
        />
      ) : (
        <StudioButton label="Добавить макрос" icon={Plus} variant="secondary" disabled />
      )}
    </StudioSection>
  );
}

interface ChainProps {
  chain: ProjectMacroChain;
  update: (change: (chain: ProjectMacroChain) => ProjectMacroChain) => void;
  assign: () => void;
  canAssign: boolean;
}

function MacroChain({ chain, update, assign, canAssign }: ChainProps) {
  const [choices, setChoices] = useState<ReturnType<typeof loadMacros> | null>(null);
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const [drag, setDrag] = useState<{ source: string; target: string } | null>(null);

  function move(source: string, target: string) {
    if (source === target) return;
    update((current) => {
      const from = current.findIndex((macro) => macro.id === source);
      const to = current.findIndex((macro) => macro.id === target);
      if (from < 0 || to < 0) return current;
      const next = [...current];
      const [moved] = next.splice(from, 1);
      next.splice(to, 0, moved);
      return next;
    });
  }

  return (
    <div className="flex flex-col gap-2 tabular-nums">
      <StudioButton
        label="Добавить макрос"
        icon={Plus}
        variant="secondary"
        active={choices !== null}
        onClick={() => setChoices(choices === null ? loadMacros() : null)}
      />
      {choices && (
        <div
          className="flex max-h-40 flex-col gap-1 overflow-y-auto"
          aria-label="Сохранённые сценарии"
        >
          {choices.length === 0 && (
            <p className="text-xs text-white/60">Сохраните макрос во вкладке «Сценарии».</p>
          )}
          {choices.map((source) => (
            <div key={source.id} className="shrink-0" title={source.name}>
              <StudioButton
                label={source.name}
                variant="secondary"
                alignLeft
                onClick={() => {
                  update((current) => [...current, instantiateMacro(source)]);
                  setChoices(null);
                }}
              />
            </div>
          ))}
        </div>
      )}
      <ol className="flex flex-col gap-2">
        {chain.map((macro, index) => {
          const open = Boolean(expanded[macro.id]);
          const toggleExpanded = () =>
            setExpanded((current) => ({ ...current, [macro.id]: !current[macro.id] }));
          return (
            <li
              key={macro.id}
              onDragOver={(event) => {
                if (!drag) return;
                event.preventDefault();
                event.dataTransfer.dropEffect = "move";
                if (drag.target !== macro.id) setDrag({ ...drag, target: macro.id });
              }}
              onDrop={(event) => {
                if (!drag) return;
                event.preventDefault();
                move(drag.source, macro.id);
                setDrag(null);
              }}
              className={`min-w-0 rounded-lg bg-white/[0.03] ring-1 ring-inset ${
                drag?.target === macro.id && drag.source !== macro.id
                  ? "ring-[#FB9F3A]"
                  : "ring-white/[0.08]"
              }`}
            >
              <div className="flex min-w-0 items-center p-1">
                <span
                  draggable
                  tabIndex={0}
                  aria-label={`Переместить макрос «${macro.name}» стрелками вверх и вниз`}
                  className="flex h-8 w-5 shrink-0 cursor-grab items-center justify-center rounded text-white/50 focus-visible:outline focus-visible:outline-white/60 active:cursor-grabbing"
                  onDragStart={(event) => {
                    event.dataTransfer.effectAllowed = "move";
                    event.dataTransfer.setData("text/plain", macro.id);
                    setDrag({ source: macro.id, target: macro.id });
                  }}
                  onDragEnd={() => setDrag(null)}
                  onKeyDown={(event) => {
                    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
                    event.preventDefault();
                    const target = chain[index + (event.key === "ArrowUp" ? -1 : 1)];
                    if (target) move(macro.id, target.id);
                  }}
                >
                  <GripVertical size={16} strokeWidth={1.5} />
                </span>
                <div className="min-w-0 flex-1" title={macro.name}>
                  <StudioButton
                    label={macro.name}
                    icon={open ? ChevronDown : ChevronRight}
                    variant="secondary"
                    alignLeft
                    onClick={toggleExpanded}
                    expanded={open}
                  />
                </div>
                <StudioIconButton
                  icon={Power}
                  label={`${macro.enabled ? "Отключить" : "Включить"} макрос «${macro.name}»`}
                  active={macro.enabled}
                  variant="ghost"
                  onClick={() =>
                    update((current) =>
                      current.map((item) =>
                        item.id === macro.id ? { ...item, enabled: !item.enabled } : item
                      )
                    )
                  }
                />
                <StudioIconButton
                  icon={Copy}
                  label={`Дублировать макрос «${macro.name}»`}
                  variant="ghost"
                  onClick={() =>
                    update((current) =>
                      current.flatMap((item) =>
                        item.id === macro.id ? [item, duplicateMacro(item)] : [item]
                      )
                    )
                  }
                />
                <StudioIconButton
                  icon={X}
                  label={`Удалить макрос «${macro.name}»`}
                  variant="ghost"
                  onClick={() =>
                    update((current) => current.filter((item) => item.id !== macro.id))
                  }
                />
              </div>
              {open && (
                <ul className="flex flex-col gap-1 px-2 pb-2">
                  {macro.steps.map((step) => {
                    const updateStep = (patch: { enabled: boolean } | { delayMs: number }) =>
                      update((current) =>
                        current.map((item) =>
                          item.id === macro.id
                            ? {
                                ...item,
                                steps: item.steps.map((action) =>
                                  action.id === step.id ? { ...action, ...patch } : action
                                ),
                              }
                            : item
                        )
                      );
                    return (
                      <li key={step.id} className="border-t border-white/[0.08]">
                        <StudioToggle
                          label={step.name || enabledControl.label}
                          checked={step.enabled}
                          onChange={(enabled) => updateStep({ enabled })}
                        />
                        <StudioSlider
                          label={delayControl.label}
                          value={step.delayMs}
                          min={delayControl.min}
                          max={Math.max(delayControl.max, step.delayMs)}
                          step={delayControl.step}
                          unit={delayControl.unit}
                          defaultValue={delayControl.defaultValue}
                          onChange={(delayMs) => updateStep({ delayMs })}
                        />
                      </li>
                    );
                  })}
                </ul>
              )}
            </li>
          );
        })}
      </ol>
      <StudioButton label="Назначить выделенным фото" disabled={!canAssign} onClick={assign} />
    </div>
  );
}
