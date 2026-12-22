import {
  closeProjectManualMeitu,
  getProjectManualMeituSession,
  openProjectManualMeitu,
  pollProjectManualMeituResult,
  projectManualMeituIsOpen,
  type ProjectManualMeituRequest,
  saveProjectManualMeitu,
} from "@shared/lib/tauri";
import { StudioButton, StudioConfirmDialog, StudioIconButton } from "@shared/ui";
import { ExternalLink, LoaderCircle, Save, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const CLOSED_POLL_MS = 2000;

function describeError(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function ProjectManualMeituAction() {
  const available = useEditorStore(
    ({ project, activePhotoId, photos, isProcessing, isUpdatingPhotos }) =>
      Boolean(project && activePhotoId && photos.some((photo) => photo.id === activePhotoId)) &&
      !isProcessing &&
      !isUpdatingPhotos
  );
  const [conflict, setConflict] = useState<{
    existing: ProjectManualMeituRequest;
    target: ProjectManualMeituRequest;
  } | null>(null);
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
      busy.current = true;
      try {
        const project = await pollProjectManualMeituResult(session);
        if (current.current !== session) return;
        if (project) {
          const store = useEditorStore.getState();
          if (store.project?.id === session.projectId) {
            store.syncProjectPhotos(project, false, [session.photoId]);
            store.setViewMode("after");
          }
          release(session);
          if (mounted.current) setError("");
          return;
        }
        if (disposed) return;
        const open = await projectManualMeituIsOpen(session);
        if (disposed || current.current !== session) return;
        consecutiveClosed = open ? 0 : consecutiveClosed + 1;
        if (consecutiveClosed >= 2) {
          busy.current = false;
          await discard(session);
        }
      } catch {
        // An unavailable WSA connection is not proof the editor closed.
        // The user can explicitly close the Apricot session at any time.
        consecutiveClosed = 0;
      } finally {
        pending = false;
        busy.current = false;
      }
    }, CLOSED_POLL_MS);
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  }, [discard, release, session]);

  const open = async (replacement?: {
    existing: ProjectManualMeituRequest;
    target: ProjectManualMeituRequest;
  }) => {
    if (busy.current || current.current) return;
    const state = useEditorStore.getState();
    const photoId = state.activePhotoId;
    if (!state.project || !photoId || state.isProcessing || !state.beginPhotoUpdate([photoId]))
      return;

    const request = { sessionId: crypto.randomUUID(), projectId: state.project.id, photoId };
    if (
      replacement &&
      (replacement.target.projectId !== request.projectId ||
        replacement.target.photoId !== request.photoId)
    ) {
      state.finishPhotoUpdate();
      setConflict(null);
      setError("Активное фото изменилось. Нажмите открыть ещё раз.");
      return;
    }
    current.current = request;
    busy.current = true;
    setError("");
    setOperation("opening");
    try {
      let existing = await getProjectManualMeituSession();
      if (existing && !(await projectManualMeituIsOpen(existing))) {
        await closeProjectManualMeitu(existing);
        existing = null;
      }
      if (existing) {
        if (
          existing.projectId === request.projectId &&
          existing.photoId === request.photoId &&
          !replacement
        ) {
          current.current = existing;
          if (mounted.current) setSession(existing);
          else {
            busy.current = false;
            void discard(existing);
          }
          return;
        }
        if (!replacement || replacement.existing.sessionId !== existing.sessionId) {
          release(request);
          if (mounted.current) setConflict({ existing, target: request });
          return;
        }
        await closeProjectManualMeitu(existing);
      }
      if (mounted.current) setConflict(null);
      await openProjectManualMeitu(request);
      if (mounted.current) setSession(request);
    } catch (reason) {
      release(request);
      if (mounted.current) {
        setOperation(null);
        setError(describeError(reason));
      }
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
    <div className="flex min-w-0 flex-col gap-2">
      {conflict && (
        <StudioConfirmDialog
          title="Закрыть предыдущее окно Meitu?"
          description="Предыдущий ручной редактор будет принудительно закрыт без сохранения в проект. Несохранённые изменения могут быть потеряны."
          confirmLabel="Закрыть и открыть фото"
          busyLabel="Закрываем редактор..."
          busy={operation !== null}
          error={error || undefined}
          onCancel={() => setConflict(null)}
          onConfirm={() => void open(conflict)}
        />
      )}
      {error && (
        <p
          role="alert"
          className="break-words rounded-lg border border-red-400/20 bg-red-400/10 px-3 py-2 text-xs text-red-300"
        >
          {error}
        </p>
      )}
      {session ? (
        <div className="flex min-w-0 items-center gap-2">
          <div className="min-w-0 flex-1">
            <StudioButton
              icon={operation === "saving" ? LoaderCircle : Save}
              label={operation === "saving" ? "Сохраняем..." : "Сохранить"}
              onClick={() => void save(session)}
              disabled={operation !== null}
              variant="secondary"
              accent="apricot"
            />
          </div>
          <div className="shrink-0">
            <StudioIconButton
              icon={X}
              label="Закрыть Meitu"
              onClick={() => void discard(session)}
              disabled={operation !== null}
            />
          </div>
          <span className="sr-only" role="status">
            Meitu открыт. Быстрое сохранение в Meitu автоматически импортирует результат в проект.
          </span>
        </div>
      ) : (
        <StudioButton
          icon={operation === "opening" ? LoaderCircle : ExternalLink}
          label={operation === "opening" ? "Открываем Meitu..." : "Открыть в Meitu"}
          onClick={() => void open()}
          disabled={!available || operation !== null}
          variant="secondary"
        />
      )}
    </div>
  );
}
