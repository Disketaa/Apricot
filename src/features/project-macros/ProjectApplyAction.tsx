import { StudioButton } from "@shared/ui";
import { useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import {
  appliedTemplateChainSignature,
  canApplyProjectTemplateChain,
  EMPTY_TEMPLATE_CHAIN,
  resolveProjectTemplateChain,
} from "./projectTemplateModel";
import { runProjectTemplates } from "./runProjectScenarios";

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
    (state) =>
      (activePhotoId && state.recipes[activePhotoId]?.templateChain) || EMPTY_TEMPLATE_CHAIN
  );
  let chainAvailable = false;
  if (chain.length) {
    try {
      resolveProjectTemplateChain(chain);
      chainAvailable = true;
    } catch {
      // A stale native binding must be removed or selected again.
    }
  }
  const signature = chainAvailable ? appliedTemplateChainSignature(chain) : "";
  const hasEligiblePhoto = photos.some(
    (photo) => selectedIds.includes(photo.id) && canApplyProjectTemplateChain(photo, signature)
  );
  const canApply =
    activePhotoId !== null &&
    chainAvailable &&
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
            !chainAvailable
              ? "Выберите доступные шаблоны"
              : hasEligiblePhoto
                ? "Применить выбранные шаблоны и сохранить результаты"
                : "Шаблоны уже применены к выбранным фото"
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
              await runProjectTemplates(activePhotoId, controller.signal);
            } catch {
              // Processing errors are reported through the existing diagnostics.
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
