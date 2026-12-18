import { MACRO_ICONS, resolveMacroAppearance } from "@features/macro-appearance/macroAppearance";
import { loadMacros } from "@features/meitu/macroModel";
import { studioAccentStyle } from "@shared/tokens/studioAccent";
import { StudioButton, StudioSection } from "@shared/ui";
import { useLayoutEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { EMPTY_MACRO_CHAIN, instantiateMacro, projectMacroModule } from "./projectMacroModel";
import { runProjectScenarios } from "./runProjectScenarios";

function ScenarioPosition({ position }: { position?: number }) {
  const previous = useRef(position);
  useLayoutEffect(() => {
    if (position !== undefined) previous.current = position;
  }, [position]);

  return (
    <span
      aria-hidden
      className={`pointer-events-none absolute top-2 right-2 grid h-5 min-w-5 place-items-center rounded-full bg-[color-mix(in_srgb,var(--studio-accent)_20%,#1C1C1E)] px-1 text-[11px] leading-none font-semibold text-[var(--studio-accent)] tabular-nums ring-1 ring-[color-mix(in_srgb,var(--studio-accent)_38%,transparent)] ring-inset transition-[opacity,scale,background-color] duration-200 ease-out motion-reduce:transition-none ${
        position === undefined ? "scale-90 opacity-0" : "scale-100 opacity-100"
      }`}
    >
      {position ?? previous.current}
    </span>
  );
}

export function ProjectMacroPanel() {
  const [scenarios] = useState(loadMacros);
  const batchAbort = useRef<AbortController | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [resultMessage, setResultMessage] = useState("");
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const chain = useEditorStore(
    (state) => (activePhotoId && state.recipes[activePhotoId]?.macroChain) || EMPTY_MACRO_CHAIN
  );
  const updateChain = useEditorStore((state) => state.updateMacroChain);
  const canApply =
    activePhotoId !== null &&
    chain.length > 0 &&
    selectedIds.length > 0 &&
    !isProcessing &&
    !isUpdatingPhotos;

  const tiles = new Map(scenarios.map((scenario) => [scenario.id, scenario]));
  const positions = new Map<string, number>();
  for (const entry of chain) {
    const id = entry.sourceMacroId;
    if (!positions.has(id)) positions.set(id, positions.size + 1);
    if (!tiles.has(id)) tiles.set(id, entry);
  }

  return (
    <StudioSection
      title={projectMacroModule.name}
      headerMeta={
        <span
          className="shrink-0 text-xs font-medium tracking-normal text-white/55 tabular-nums"
          aria-live="polite"
        >
          Выделено фото: {selectedIds.length}
        </span>
      }
    >
      {tiles.size > 0 ? (
        <div className="grid grid-cols-2 gap-2">
          {Array.from(tiles, ([id, scenario]) => {
            const appearance = resolveMacroAppearance(scenario.appearance);
            const position = positions.get(id);
            return (
              <div
                key={id}
                className="relative min-w-0"
                style={studioAccentStyle(appearance.color)}
              >
                <StudioButton
                  label={scenario.name}
                  description={position === undefined ? undefined : `Позиция ${position}`}
                  pressed={position !== undefined}
                  active={position !== undefined}
                  icon={MACRO_ICONS[appearance.icon].icon}
                  accent={appearance.color}
                  variant="secondary"
                  tile
                  disabled={!activePhotoId || isProcessing}
                  onClick={() => {
                    if (!activePhotoId) return;
                    updateChain(activePhotoId, (current) =>
                      current.some((entry) => entry.sourceMacroId === id)
                        ? current.filter((entry) => entry.sourceMacroId !== id)
                        : [...current, instantiateMacro(scenario, id)]
                    );
                  }}
                />
                <ScenarioPosition position={position} />
              </div>
            );
          })}
        </div>
      ) : (
        <p className="text-xs text-white/60">Создайте сценарий во вкладке «Сценарии».</p>
      )}
      {tiles.size > 0 && !activePhotoId && (
        <p className="text-xs text-white/60">Добавьте фото, чтобы выбрать сценарии.</p>
      )}
      <StudioButton
        label={
          cancelling
            ? "Завершение кадра…"
            : batchAbort.current
              ? "Остановить после кадра"
              : isProcessing
                ? "Обработка…"
                : "Применить"
        }
        description="Запустить выбранные сценарии и сохранить результаты"
        variant="secondary"
        accent="apricot"
        disabled={(!canApply && !batchAbort.current) || cancelling}
        onClick={async () => {
          if (batchAbort.current) {
            batchAbort.current.abort();
            setCancelling(true);
            return;
          }
          if (!canApply) return;
          const controller = new AbortController();
          batchAbort.current = controller;
          setResultMessage("");
          try {
            const result = await runProjectScenarios(activePhotoId, controller.signal);
            const summary = `${result.cancelled ? "Обработка остановлена. " : ""}Сохранено фото: ${result.saved} из ${result.total}`;
            setResultMessage(
              result.failures.length ? `${summary}. ${result.failures[0]}` : summary
            );
          } catch (error) {
            setResultMessage(error instanceof Error ? error.message : String(error));
          } finally {
            batchAbort.current = null;
            setCancelling(false);
          }
        }}
      />
      {resultMessage && (
        <p role="status" className="break-words text-xs text-white/60 tabular-nums">
          {resultMessage}
        </p>
      )}
    </StudioSection>
  );
}
