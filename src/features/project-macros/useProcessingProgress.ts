import { useRef } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import { type ProcessingProgressState, reduceProcessingProgress } from "./processingProgress";

export function useProcessingProgress() {
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const processingPhotoIds = useEditorStore((state) => state.processingPhotoIds);
  const queuedPhotoIds = useEditorStore((state) => state.queuedPhotoIds);
  const selectedPhotoIds = useEditorStore((state) => state.selectedPhotoIds);
  const photos = useEditorStore((state) => state.photos);
  const batchProgress = useEditorStore((state) => state.batchProgress);
  const incomingProgress = useEditorStore((state) => state.progress);
  const photoId = processingPhotoIds[0];
  const stateRef = useRef<ProcessingProgressState>({ progress: null });
  const sessionRef = useRef(false);
  const ignoredProgressRef = useRef<typeof incomingProgress>(null);
  const photoChanged = sessionRef.current && stateRef.current.photoId !== photoId;

  if (!isProcessing) {
    sessionRef.current = false;
    stateRef.current = { progress: null };
    ignoredProgressRef.current = null;
  } else {
    if (!sessionRef.current || photoChanged) {
      stateRef.current = { progress: null, photoId };
      sessionRef.current = true;
      if (photoChanged) ignoredProgressRef.current = incomingProgress;
    }
    if (incomingProgress && incomingProgress !== ignoredProgressRef.current) {
      stateRef.current = reduceProcessingProgress(stateRef.current, {
        ...incomingProgress,
        photoId,
      });
      ignoredProgressRef.current = null;
    }
  }

  const progress = isProcessing ? stateRef.current.progress : null;
  return {
    isProcessing,
    processingPhotoIds,
    queuedPhotoIds,
    selectedPhotoIds,
    photos,
    batchProgress,
    progress,
    photoId: photoId ?? null,
    snapshot: {
      isProcessing,
      processingPhotoIds,
      queuedPhotoIds,
      selectedPhotoIds,
      photos,
      progress,
      batchProgress,
    },
  };
}
