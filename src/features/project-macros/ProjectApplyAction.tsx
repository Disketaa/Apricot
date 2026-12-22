import { setMeituVisualTrace } from "@shared/lib/tauri";
import { StudioButton, StudioToggle } from "@shared/ui";
import { useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  appliedChainSignature,
  canApplyProjectMacroChain,
  EMPTY_MACRO_CHAIN,
} from "./projectMacroModel";
import { runProjectScenarios } from "./runProjectScenarios";

export function ProjectApplyAction() {
  const batchAbort = useRef<AbortController | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [starting, setStarting] = useState(false);
  const [resultMessage, setResultMessage] = useState("");
  const [visualTrace, setVisualTrace] = useState(false);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const photos = useEditorStore((state) => state.photos);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const chain = useEditorStore(
    (state) => (activePhotoId && state.recipes[activePhotoId]?.macroChain) || EMPTY_MACRO_CHAIN
  );
  const signature = chain.length ? appliedChainSignature(chain) : "";
  const hasEligiblePhoto = photos.some(
    (photo) => selectedIds.includes(photo.id) && canApplyProjectMacroChain(photo, signature)
  );
  const canApply =
    activePhotoId !== null &&
    chain.length > 0 &&
    hasEligiblePhoto &&
    !isProcessing &&
    !isUpdatingPhotos;

  return (
    <div className="flex min-w-0 items-center gap-3" aria-busy={starting || isProcessing}>
      {import.meta.env.DEV && (
        <fieldset className="w-32 shrink-0" disabled={isProcessing || batchAbort.current !== null}>
          <StudioToggle label="Visual Trace" checked={visualTrace} onChange={setVisualTrace} />
        </fieldset>
      )}
      {starting && (
        <span role="status" className="shrink-0 text-xs text-white/70">
          Подготовка обработки…
        </span>
      )}
      {isProcessing && batchAbort.current && (
        <span role="status" className="shrink-0 text-xs tabular-nums">
          Обработка…
        </span>
      )}
      {resultMessage && (
        <span
          role="status"
          className="max-w-64 truncate text-xs text-white/60 tabular-nums"
          title={resultMessage}
        >
          {resultMessage}
        </span>
      )}
      <div className="shrink-0">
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
          description={
            hasEligiblePhoto
              ? "Запустить выбранные сценарии и сохранить результаты"
              : "Сценарии уже применены к выбранным фото"
          }
          variant="secondary"
          accent="apricot"
          disabled={(!canApply && !batchAbort.current) || cancelling}
          onClick={async () => {
            if (batchAbort.current) {
              batchAbort.current.abort();
              setCancelling(true);
              return;
            }
            if (!canApply || !activePhotoId) return;
            const controller = new AbortController();
            batchAbort.current = controller;
            setStarting(true);
            setResultMessage("");
            try {
              if (import.meta.env.DEV && visualTrace) await setMeituVisualTrace(true);
              const result = await runProjectScenarios(
                activePhotoId,
                1,
                controller.signal,
                () => undefined
              );
              const summary = `${result.cancelled ? "Обработка остановлена. " : ""}Сохранено фото: ${result.saved} из ${result.total}`;
              setResultMessage(
                result.failures.length ? `${summary}. ${result.failures[0]}` : summary
              );
            } catch (error) {
              setResultMessage(error instanceof Error ? error.message : String(error));
            } finally {
              if (import.meta.env.DEV && visualTrace) {
                await setMeituVisualTrace(false).catch((error: unknown) =>
                  setResultMessage(`Не удалось выключить Visual Trace: ${String(error)}`)
                );
              }
              batchAbort.current = null;
              setStarting(false);
              setCancelling(false);
            }
          }}
        />
      </div>
    </div>
  );
}
