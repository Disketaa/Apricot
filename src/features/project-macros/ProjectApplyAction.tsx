import { StudioButton } from "@shared/ui";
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
  const stopping = batchAbort.current !== null || cancelling;

  return (
    <div className="flex min-w-0 items-center gap-3" aria-busy={starting || isProcessing}>
      <div className="shrink-0">
        <StudioButton
          label={stopping ? "Остановить" : "Применить"}
          description={
            hasEligiblePhoto
              ? "Запустить выбранные сценарии и сохранить результаты"
              : "Сценарии уже применены к выбранным фото"
          }
          variant={stopping ? "destructive" : "secondary"}
          accent="apricot"
          disabled={(!canApply && !stopping) || cancelling}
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
            try {
              await runProjectScenarios(activePhotoId, 1, controller.signal, () => undefined);
            } catch {
              // Ошибка обработки не выводится в хотбар.
            } finally {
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
