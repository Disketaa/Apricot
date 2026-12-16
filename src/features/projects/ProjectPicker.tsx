import { MeituMacroPanel } from "@features/meitu/MeituMacroPanel";
import { createProject, deleteProject, listProjects } from "@shared/lib/tauri";
import type { Project } from "@shared/types";
import { StudioButton, StudioConfirmDialog, StudioIconButton, StudioTextInput } from "@shared/ui";
import { ArrowLeft, FolderOpen, Plus, X } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import apricotLogo from "../../../src-tauri/icons/128x128.png";

export const ProjectPicker: React.FC<{ onClose: () => void }> = ({ onClose }) => {
  const [tab, setTab] = useState<"projects" | "macros">("projects");
  const [isLeavingTab, setIsLeavingTab] = useState(false);
  const tabTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const tabPending = useRef(false);
  const switchTab = (next: "projects" | "macros") => {
    if (next === tab || tabPending.current) return;
    tabPending.current = true;
    setIsLeavingTab(true);
    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    tabTimer.current = setTimeout(
      () => {
        setTab(next);
        setIsLeavingTab(false);
        tabPending.current = false;
        tabTimer.current = null;
      },
      reducedMotion ? 0 : 160
    );
  };
  useEffect(
    () => () => {
      if (tabTimer.current !== null) clearTimeout(tabTimer.current);
    },
    []
  );
  const processing = useEditorStore((state) => state.isProcessing);
  const [projects, setProjects] = useState<Project[]>([]);
  const [deleting, setDeleting] = useState<Project | null>(null);
  const [deleteError, setDeleteError] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const setProject = useEditorStore((state) => state.setProject);
  const current = useEditorStore((state) => state.project);
  useEffect(() => {
    void listProjects()
      .then(setProjects)
      .catch((e) => setError(String(e)))
      .finally(() => setLoading(false));
  }, []);
  const open = (project: Project) => {
    setProject(project);
    localStorage.setItem("photoes:lastProject", project.id);
    onClose();
  };
  const create = async () => {
    if (!name.trim() || busy) return;
    setBusy(true);
    setError("");
    try {
      open(await createProject(name));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  const confirmDelete = async () => {
    if (!deleting || busy) return;
    setBusy(true);
    setDeleteError("");
    try {
      await deleteProject(deleting.id);
      setProjects((items) => items.filter((item) => item.id !== deleting.id));
      if (current?.id === deleting.id) setProject(null);
      if (localStorage.getItem("photoes:lastProject") === deleting.id)
        localStorage.removeItem("photoes:lastProject");
      setDeleting(null);
    } catch (e) {
      setDeleteError(String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <main className="flex h-screen w-screen overflow-hidden bg-[#111113] text-white">
      {deleting && (
        <StudioConfirmDialog
          title="Удалить проект?"
          description={`Проект «${deleting.name}» и все его фотографии до и после будут удалены с диска без возможности восстановления.`}
          busy={busy}
          error={deleteError}
          onCancel={() => setDeleting(null)}
          onConfirm={() => void confirmDelete()}
        />
      )}
      <aside className="flex w-60 shrink-0 flex-col border-r border-white/[0.08] bg-[#171719] p-6">
        <div className="flex items-center gap-3 text-base font-semibold">
          <img src={apricotLogo} alt="" className="h-9 w-9 object-contain" />
          Apricot
        </div>
        <div className="mt-12 text-xs font-medium text-white/40">РАБОЧЕЕ ПРОСТРАНСТВО</div>
        <div className="mt-4 flex flex-col gap-2">
          <StudioButton
            label="Проекты"
            variant="secondary"
            active={tab === "projects"}
            disabled={processing || isLeavingTab}
            onClick={() => switchTab("projects")}
          />
          <StudioButton
            label="Сценарии"
            variant="secondary"
            active={tab === "macros"}
            disabled={isLeavingTab}
            onClick={() => switchTab("macros")}
          />
        </div>
        {current && (
          <div className="mt-auto">
            <StudioButton
              icon={ArrowLeft}
              label="Вернуться в редактор"
              variant="secondary"
              disabled={processing}
              onClick={onClose}
            />
          </div>
        )}
      </aside>
      <section className="min-w-0 flex-1 overflow-y-auto px-12 py-12">
        <div
          key={tab}
          className={`screen-transition h-full ${isLeavingTab ? "screen-transition--leaving" : "screen-transition--entering"}`}
        >
          {tab === "macros" ? (
            <div className="mx-auto flex h-full w-full max-w-[1800px] flex-col overflow-hidden">
              <div className="shrink-0">
                <p className="text-xs font-medium tracking-wide text-white/35">
                  APRICOT / СЦЕНАРИИ
                </p>
                <h1 className="mt-4 text-3xl font-semibold tracking-tight">Сценарии</h1>
                <p className="mt-2 text-sm text-white/45">
                  Настройка действий Meitu на стандартном фото.
                </p>
              </div>
              <div className="mt-8 flex min-h-0 min-w-0 flex-1 overflow-hidden rounded-xl border border-white/[0.08] bg-[#1C1C1E]">
                <MeituMacroPanel />
              </div>
            </div>
          ) : (
            <div className="mx-auto max-w-4xl">
              <p className="text-xs font-medium tracking-wide text-white/35">APRICOT / ПРОЕКТЫ</p>
              <h1 className="mt-4 text-3xl font-semibold tracking-tight">Ваши проекты</h1>
              <p className="mt-2 text-sm text-white/45">
                Создайте проект или продолжите работу с фотографиями.
              </p>
              <div className="mt-10 rounded-xl border border-white/[0.08] bg-[#1C1C1E] p-6">
                <div className="text-sm font-medium">Новый проект</div>
                <p className="mt-1 text-xs text-white/45">
                  Фотографии и результаты сохранятся в отдельной папке.
                </p>
                <div className="mt-4 flex max-w-lg gap-2">
                  <StudioTextInput
                    value={name}
                    onChange={setName}
                    placeholder="Название проекта"
                    onEnter={() => void create()}
                  />
                  <div className="w-36 shrink-0">
                    <StudioButton
                      icon={Plus}
                      label="Создать"
                      disabled={busy || !name.trim()}
                      onClick={() => void create()}
                    />
                  </div>
                </div>
                {error && (
                  <div role="alert" className="mt-3 text-xs text-red-400">
                    {error}
                  </div>
                )}
              </div>
              <div className="mt-10 flex items-center justify-between">
                <h2 className="text-sm font-medium">Сохранённые проекты</h2>
                <span className="text-xs text-white/35 tabular-nums">{projects.length}</span>
              </div>
              <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
                {projects.map((project) => (
                  <div
                    key={project.id}
                    className="flex min-w-0 flex-col gap-4 rounded-xl border border-white/[0.08] bg-[#1C1C1E] p-4"
                  >
                    <div className="flex items-center gap-3">
                      <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-white/[0.05] text-white/60">
                        <FolderOpen size={19} strokeWidth={1.5} />
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-sm font-medium" title={project.name}>
                          {project.name}
                        </div>
                        <div className="mt-1 text-xs text-white/40 tabular-nums">
                          {project.photos.length} фото
                        </div>
                      </div>
                      <StudioIconButton
                        icon={X}
                        label={`Удалить проект ${project.name}`}
                        disabled={busy}
                        onClick={() => {
                          setDeleteError("");
                          setDeleting(project);
                        }}
                      />
                    </div>
                    <StudioButton
                      label="Открыть"
                      variant="secondary"
                      onClick={() => open(project)}
                    />
                  </div>
                ))}
              </div>
              {!loading && projects.length === 0 && (
                <div className="mt-4 rounded-xl border border-dashed border-white/10 py-12 text-center text-sm text-white/35">
                  Здесь появятся ваши проекты
                </div>
              )}
            </div>
          )}
        </div>
      </section>
    </main>
  );
};
