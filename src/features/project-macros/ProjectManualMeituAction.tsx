import {
  closeProjectManualMeitu,
  openProjectManualMeitu,
  projectManualMeituIsOpen,
  type ProjectManualMeituRequest,
  saveProjectManualMeitu,
} from "@shared/lib/tauri";
import { DESIGN_TOKENS } from "@shared/tokens/designTokens";
import { StudioIconButton } from "@shared/ui";
import { ExternalLink, LoaderCircle, Save, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const CLOSED_POLL_MS = 2000;

function describeError(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function ProjectManualMeituAction() {
  const available = useEditorStore(
    ({ project, activePhotoId, selectedPhotoIds, isProcessing, isUpdatingPhotos }) =>
      Boolean(project && activePhotoId && selectedPhotoIds.includes(activePhotoId)) &&
      !isProcessing &&
      !isUpdatingPhotos
  );
  const [session, setSession] = useState<ProjectManualMeituRequest | null>(null);
  const [operation, setOperation] = useState<"opening" | "saving" | "closing" | null>(null);
  const [error, setError] = useState("");
  const current = useRef<ProjectManualMeituRequest | null>(null);
  const mounted = useRef(false);
  const busy = useRef(false);

  const release = useCallback((request: ProjectManualMeituRequest) => {
    if (current.current !== request) return;
    current.current = null;
    const store = useEditorStore.getState();
    store.finishPhotoUpdate();
    if (mounted.current) setSession(null);
  }, []);

  const discard = useCallback(
    async (request: ProjectManualMeituRequest) => {
      if (busy.current || current.current !== request) return;
      busy.current = true;
      if (mounted.current) setOperation("closing");
      try {
        await closeProjectManualMeitu(request);
        release(request);
        if (mounted.current) setError("");
      } catch (reason) {
        if (mounted.current) setError(describeError(reason));
      } finally {
        busy.current = false;
        if (mounted.current) setOperation(null);
      }
    },
    [release]
  );

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (current.current) void discard(current.current);
    };
  }, [discard]);

  useEffect(() => {
    if (!session) return;
    let disposed = false;
    let pending = false;
    let consecutiveClosed = 0;
    const timer = window.setInterval(async () => {
      if (pending || busy.current) return;
      pending = true;
      try {
        const open = await projectManualMeituIsOpen(session);
        if (disposed || busy.current || current.current !== session) return;
        consecutiveClosed = open ? 0 : consecutiveClosed + 1;
        if (consecutiveClosed >= 2) await discard(session);
      } catch {
        // An unavailable WSA connection is not proof the editor closed.
        // The user can explicitly close the Apricot session at any time.
        consecutiveClosed = 0;
      } finally {
        pending = false;
      }
    }, CLOSED_POLL_MS);
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  }, [discard, session]);

  const open = async () => {
    if (busy.current || current.current) return;
    const state = useEditorStore.getState();
    const photoId = state.activePhotoId;
    if (
      !state.project ||
      !photoId ||
      !state.selectedPhotoIds.includes(photoId) ||
      state.isProcessing ||
      !state.beginPhotoUpdate([photoId])
    )
      return;

    const request = { sessionId: crypto.randomUUID(), projectId: state.project.id, photoId };
    current.current = request;
    busy.current = true;
    setError("");
    setOperation("opening");
    try {
      await openProjectManualMeitu(request);
      if (mounted.current) setSession(request);
    } catch (reason) {
      release(request);
      if (mounted.current) setError(describeError(reason));
    } finally {
      busy.current = false;
      if (mounted.current) setOperation(null);
      else if (current.current === request) void discard(request);
    }
  };

  const save = async (request: ProjectManualMeituRequest) => {
    if (busy.current || current.current !== request) return;
    busy.current = true;
    setOperation("saving");
    setError("");
    try {
      const project = await saveProjectManualMeitu(request);
      const store = useEditorStore.getState();
      if (store.project?.id === request.projectId) {
        store.syncProjectPhotos(project, false, [request.photoId]);
        store.setViewMode("after");
      }
      release(request);
    } catch (reason) {
      if (mounted.current) setError(describeError(reason));
    } finally {
      busy.current = false;
      if (mounted.current) setOperation(null);
      else if (current.current === request) void discard(request);
    }
  };

  return (
    <div className="relative flex shrink-0 items-center gap-1">
      {session ? (
        <>
          <StudioIconButton
            icon={operation === "saving" ? LoaderCircle : Save}
            label={operation === "saving" ? "Сохраняем в проект…" : "Сохранить из Meitu в проект"}
            onClick={() => void save(session)}
            disabled={operation !== null}
            variant="ghost"
          />
          <StudioIconButton
            icon={X}
            label="Закрыть Meitu без сохранения в проект"
            onClick={() => void discard(session)}
            disabled={operation !== null}
            variant="ghost"
          />
          <span className="sr-only" role="status">
            Meitu открыт. Чтобы добавить результат в проект, сохраните его из Apricot.
          </span>
        </>
      ) : (
        <StudioIconButton
          icon={operation === "opening" ? LoaderCircle : ExternalLink}
          label={operation === "opening" ? "Открываем Meitu…" : "Открыть выбранное фото в Meitu"}
          onClick={() => void open()}
          disabled={!available || operation !== null}
          variant="ghost"
        />
      )}
      {error && (
        <span
          role="alert"
          className="absolute right-0 bottom-full z-10 mb-2 w-max max-w-64 rounded-lg border border-red-400/20 px-3 py-2 text-xs text-red-300 shadow-lg"
          style={{ backgroundColor: DESIGN_TOKENS.colors.panel }}
        >
          {error}
        </span>
      )}
    </div>
  );
}
