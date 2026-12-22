import { BenchmarkWorkspace } from "@features/benchmark/BenchmarkWorkspace";
import { MeituTemplatesWorkspace } from "@features/meitu-templates/MeituTemplatesWorkspace";
import {
  type MeituTemplateBinding,
  readMeituTemplateBindings,
} from "@features/meitu-templates/templateBindings";
import { createProject, deleteProject, listProjects, openMeituConsent } from "@shared/lib/tauri";
import type { Project } from "@shared/types";
import {
  StudioButton,
  StudioConfirmDialog,
  StudioGalleryItem,
  StudioGalleryPage,
} from "@shared/ui";
import { getVersion } from "@tauri-apps/api/app";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  ArrowRight,
  Clock,
  FlaskConical,
  FolderOpen,
  Layers,
  MousePointerClick,
  Smartphone,
} from "lucide-react";
import React, { useEffect, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

import apricotLogo from "../../../src-tauri/icons/128x128.png";

const WORKSPACE_ENTRY = "h-full motion-safe:animate-[screen-enter_180ms_ease-out_both]";

const MEITU_PROFILES = [
  { worker: 0, label: "Открыть профиль 1" },
  { worker: 1, label: "Открыть профиль 2" },
  { worker: 2, label: "Открыть профиль 3" },
];

export const ProjectPicker: React.FC<{ onClose: () => void }> = ({ onClose }) => {
  const [tab, setTab] = useState<"projects" | "templates" | "benchmark">("projects");
  const [benchmarkVisited, setBenchmarkVisited] = useState(false);
  const [templateCatalog, setTemplateCatalog] = useState<{
    bindings: MeituTemplateBinding[];
    error: string;
  }>(() => {
    try {
      return { bindings: readMeituTemplateBindings(), error: "" };
    } catch (error) {
      return { bindings: [], error: error instanceof Error ? error.message : String(error) };
    }
  });
  const processing = useEditorStore((state) => state.isProcessing);
  const [projects, setProjects] = useState<Project[]>([]);
  const [deleting, setDeleting] = useState<Project | null>(null);
  const [deleteError, setDeleteError] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [loading, setLoading] = useState(true);
  const [version, setVersion] = useState("");
  const [openingMeitu, setOpeningMeitu] = useState(false);
  const [meituError, setMeituError] = useState("");
  const openMeitu = async (profileWorker: number) => {
    setOpeningMeitu(true);
    setMeituError("");
    try {
      await openMeituConsent(profileWorker);
    } catch (e) {
      setMeituError(String(e));
    } finally {
      setOpeningMeitu(false);
    }
  };
  const setProject = useEditorStore((state) => state.setProject);
  const current = useEditorStore((state) => state.project);
  // Buttons make sense only when the picker was opened intentionally from the
  // editor with a project already open, not on automatic screen transitions.
  const [showProjectActions] = useState(() => current !== null);
  useEffect(() => {
    void getVersion().then(setVersion).catch(console.error);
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
  const closeProject = () => {
    setProject(null);
    localStorage.removeItem("photoes:lastProject");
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
      if (current?.id === deleting.id) closeProject();
      else if (localStorage.getItem("photoes:lastProject") === deleting.id)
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
          <div className="flex flex-col">
            <span>Apricot</span>
            <span className="text-xs font-normal text-white/60 tabular-nums">{version}</span>
          </div>
        </div>
        <div className="mt-12 text-xs font-medium text-white/40">РАБОЧЕЕ ПРОСТРАНСТВО</div>
        <div className="mt-4 flex flex-col gap-2">
          <StudioButton
            icon={FolderOpen}
            label="Проекты"
            variant="secondary"
            active={tab === "projects"}
            alignLeft
            disabled={processing}
            onClick={() => setTab("projects")}
          />
          <StudioButton
            icon={Layers}
            label="Шаблоны"
            variant="secondary"
            active={tab === "templates"}
            alignLeft
            disabled={processing}
            onClick={() => setTab("templates")}
          />
          <StudioButton
            icon={MousePointerClick}
            label="Сценарии"
            variant="secondary"
            alignLeft
            disabled
          />
          <StudioButton
            icon={FlaskConical}
            label="Бенчмарк"
            variant="secondary"
            active={tab === "benchmark"}
            alignLeft
            disabled={processing}
            onClick={() => {
              setBenchmarkVisited(true);
              setTab("benchmark");
            }}
          />
        </div>
        <hr className="my-4 border-white/[0.08]" />
        <div className="flex flex-col gap-2" role="group" aria-labelledby="meitu-profiles-heading">
          <div id="meitu-profiles-heading" className="text-xs font-medium text-white/40">
            ПРОФИЛИ MEITU
          </div>
          {MEITU_PROFILES.map(({ worker, label }) => (
            <StudioButton
              key={worker}
              icon={Smartphone}
              label={label}
              variant="secondary"
              alignLeft
              disabled={processing || openingMeitu}
              onClick={() => void openMeitu(worker)}
            />
          ))}
          {meituError ? (
            <p className="text-xs text-red-400" role="alert">
              {meituError}
            </p>
          ) : null}
        </div>
        {current && showProjectActions && (
          <div className="mt-auto flex flex-col gap-2">
            <StudioButton
              icon={ArrowRight}
              label="Вернуться в редактор"
              variant="secondary"
              disabled={processing}
              onClick={onClose}
            />
            <StudioButton
              label="Закрыть проект"
              variant="secondary"
              disabled={processing || busy}
              onClick={closeProject}
            />
          </div>
        )}
      </aside>
      <section className="min-w-0 flex-1 overflow-y-auto px-6 py-12">
        <div
          hidden={tab !== "benchmark"}
          className={tab === "benchmark" ? WORKSPACE_ENTRY : "h-full"}
        >
          {benchmarkVisited ? <BenchmarkWorkspace templates={templateCatalog.bindings} /> : null}
        </div>
        {tab === "templates" ? (
          <div className={WORKSPACE_ENTRY}>
            <MeituTemplatesWorkspace
              bindings={templateCatalog.bindings}
              catalogError={templateCatalog.error}
              openingMeitu={openingMeitu}
              disabled={processing}
              onOpenMeitu={() => void openMeitu(0)}
              onBindingsChange={(bindings) => setTemplateCatalog({ bindings, error: "" })}
            />
          </div>
        ) : null}
        {tab === "projects" ? (
          <div className={WORKSPACE_ENTRY}>
            <StudioGalleryPage
              eyebrow="APRICOT / ПРОЕКТЫ"
              title="Ваши проекты"
              subtitle="Создайте проект или продолжите работу с фотографиями."
              createTitle="Новый проект"
              createHint="Фотографии и результаты сохранятся в отдельной папке."
              placeholder="Название проекта"
              name={name}
              onNameChange={setName}
              onCreate={() => void create()}
              creating={busy}
              error={error}
              sectionTitle="Сохранённые проекты"
              count={projects.length}
              emptyText="Здесь появятся ваши проекты"
              empty={!loading && projects.length === 0}
            >
              {projects.map((project) => (
                <StudioGalleryItem
                  key={project.id}
                  label={project.name}
                  backgroundSrc={
                    project.photos[0]?.thumbnailPath
                      ? convertFileSrc(project.photos[0].thumbnailPath)
                      : undefined
                  }
                  meta={
                    <>
                      <span className="truncate">{`${project.photos.length} фото`}</span>
                      {project.modifiedAt > 0 && (
                        <>
                          <span>·</span>
                          <Clock size={12} strokeWidth={1.5} className="shrink-0 text-white/30" />
                          <span>{new Date(project.modifiedAt).toLocaleDateString("ru-RU")}</span>
                        </>
                      )}
                    </>
                  }
                  icon={FolderOpen}
                  disabled={busy}
                  onDelete={() => {
                    setDeleteError("");
                    setDeleting(project);
                  }}
                  onOpen={() => open(project)}
                />
              ))}
            </StudioGalleryPage>
          </div>
        ) : null}
      </section>
    </main>
  );
};
