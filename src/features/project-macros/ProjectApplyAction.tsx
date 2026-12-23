import { StudioButton } from "@shared/ui";
import { Play } from "lucide-react";
import { create } from "zustand";

import { useEditorStore } from "@/store/useEditorStore";

import {
  appliedTemplateChainSignature,
  canApplyProjectTemplateChain,
  resolveProjectTemplateChain,
} from "./projectTemplateModel";
import { runProjectTemplates } from "./runProjectScenarios";

const useApplyOperation = create<{ controller: AbortController | null; cancelling: boolean }>(
  () => ({ controller: null, cancelling: false })
);

export function ProjectApplyAction({ sidebar = false }: { sidebar?: boolean }) {
  const stopping = useApplyOperation((state) => state.controller !== null);
  const cancelling = useApplyOperation((state) => state.cancelling);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const photos = useEditorStore((state) => state.photos);
  const selectedIds = useEditorStore((state) => state.selectedPhotoIds);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const chain = useEditorStore((state) => state.templateSelection);
  let chainAvailable = false;
  if (chain.length === 1) {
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
  return (
    <div
      className={sidebar ? "w-full" : "flex min-w-0 items-center gap-3"}
      aria-busy={stopping || isProcessing}
    >
      <div className={sidebar ? "w-full" : "shrink-0"}>
        <StudioButton
          label={stopping ? "Остановить" : sidebar ? "Начать обработку" : "Применить"}
          icon={sidebar && !stopping ? Play : undefined}
          description={
            !chainAvailable
              ? "Выберите один доступный шаблон"
              : hasEligiblePhoto
                ? "Применить выбранный шаблон и сохранить результаты"
                : "Шаблон уже применён к выбранным фото"
          }
          variant={stopping ? "destructive" : sidebar ? "primary" : "secondary"}
          accent={sidebar ? undefined : "apricot"}
          disabled={(!canApply && !stopping) || cancelling}
          onClick={async () => {
            const operation = useApplyOperation.getState();
            if (operation.controller) {
              if (!operation.cancelling) {
                useApplyOperation.setState({ cancelling: true });
                operation.controller.abort();
              }
              return;
            }
            if (!canApply || !activePhotoId) return;
            const controller = new AbortController();
            useApplyOperation.setState({ controller });
            try {
              await runProjectTemplates(activePhotoId, controller.signal, chain);
            } catch {
              // Processing errors are reported through the existing diagnostics.
            } finally {
              useApplyOperation.setState({ controller: null, cancelling: false });
            }
          }}
        />
      </div>
    </div>
  );
}
