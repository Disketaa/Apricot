import { Filmstrip } from "@features/filmstrip/Filmstrip";
import { PhotoSelectionSurface } from "@features/filmstrip/PhotoSelectionSurface";
import { Inspector } from "@features/inspector/Inspector";
import { ProjectPicker } from "@features/projects/ProjectPicker";
import { uploadPhoto } from "@features/projects/uploadPhoto";
import { Viewport } from "@features/viewport/Viewport";
import { onMeituProgress } from "@shared/lib/tauri";
import type { ViewMode } from "@shared/types";
import {
  type SegmentedOption,
  StudioButton,
  StudioIconButton,
  StudioSegmentedControl,
} from "@shared/ui";
import { Plus, Sparkles } from "lucide-react";
import React, { useEffect, useRef, useState } from "react";

import { useEditorStore } from "@/store/useEditorStore";

const VIEW_MODE_OPTIONS: SegmentedOption<ViewMode>[] = [
  { value: "after", label: "После" },
  { value: "before", label: "До" },
  { value: "split", label: "Сравнение" },
];

export const AppShell: React.FC = () => {
  const [showProjects, setShowProjects] = useState(true);
  const [isLeavingScreen, setIsLeavingScreen] = useState(false);
  const transitionTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const transitionPending = useRef(false);
  const navigateTo = (projects: boolean) => {
    if (transitionPending.current) return;
    transitionPending.current = true;
    setIsLeavingScreen(true);
    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    transitionTimer.current = setTimeout(
      () => {
        setShowProjects(projects);
        setIsLeavingScreen(false);
        transitionPending.current = false;
        transitionTimer.current = null;
      },
      reducedMotion ? 0 : 160
    );
  };

  useEffect(
    () => () => {
      if (transitionTimer.current !== null) clearTimeout(transitionTimer.current);
    },
    []
  );
  const project = useEditorStore((state) => state.project);
  const isProcessing = useEditorStore((state) => state.isProcessing);
  const isUpdatingPhotos = useEditorStore((state) => state.isUpdatingPhotos);
  const photos = useEditorStore((state) => state.photos);
  const activePhotoId = useEditorStore((state) => state.activePhotoId);
  const activeToolId = useEditorStore((state) => state.activeToolId);
  const viewMode = useEditorStore((state) => state.viewMode);
  const setActiveToolId = useEditorStore((state) => state.setActiveToolId);
  const setViewMode = useEditorStore((state) => state.setViewMode);
  const selectNextPhoto = useEditorStore((state) => state.selectNextPhoto);
  const selectPrevPhoto = useEditorStore((state) => state.selectPrevPhoto);
  const addLog = useEditorStore((state) => state.addLog);
  const setProgress = useEditorStore((state) => state.setProgress);
  const inProjectPicker = showProjects || !project;
  const toolbarDisabled = isProcessing || isUpdatingPhotos || isLeavingScreen;

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (inProjectPicker || e.ctrlKey || e.metaKey || e.altKey) return;
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        return;
      }

      if (e.code === "ArrowLeft" || e.code === "KeyA") {
        e.preventDefault();
        selectPrevPhoto();
      } else if (e.code === "ArrowRight" || e.code === "KeyD") {
        e.preventDefault();
        selectNextPhoto();
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [inProjectPicker, selectNextPhoto, selectPrevPhoto]);

  useEffect(() => {
    const unlistenPromise = onMeituProgress((progress) => {
      setProgress(progress);
    });

    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [addLog, setProgress]);

  const activeIndex = photos.findIndex((p) => p.id === activePhotoId);
  if (inProjectPicker)
    return (
      <div
        key="projects"
        className={`screen-transition ${isLeavingScreen ? "screen-transition--leaving" : "screen-transition--entering"}`}
      >
        <ProjectPicker onClose={() => navigateTo(false)} />
      </div>
    );

  return (
    <PhotoSelectionSurface
      key="editor"
      className={`screen-transition relative flex h-screen w-screen flex-col overflow-hidden bg-[#111113] text-white select-none ${isLeavingScreen ? "screen-transition--leaving" : "screen-transition--entering"}`}
    >
      {/* Fullscreen Viewport behind translucent panels */}
      <div className="absolute inset-0 z-0 flex">
        <Viewport />
      </div>

      {/* Top Toolbar (44px) */}
      <header className="relative z-10 grid h-11 w-full shrink-0 grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-4 border-b border-white/[0.12] bg-[#1C1C1E]/45 px-3 backdrop-blur-2xl backdrop-saturate-180">
        <div className="flex min-w-0 items-center gap-3">
          <div className="shrink-0">
            <StudioButton
              label="Проекты"
              variant="secondary"
              disabled={toolbarDisabled}
              onClick={() => navigateTo(true)}
            />
          </div>
          <span className="min-w-0 truncate text-xs font-medium text-white/80" title={project.name}>
            {project.name}
          </span>
        </div>

        <StudioSegmentedControl
          options={VIEW_MODE_OPTIONS}
          value={viewMode}
          onChange={setViewMode}
        />

        <div className="flex min-w-0 items-center justify-end gap-3">
          {activeIndex >= 0 && (
            <span className="shrink-0 text-xs font-medium whitespace-nowrap text-white/60 tabular-nums">
              {activeIndex + 1} / {photos.length}
            </span>
          )}
          <div className="shrink-0">
            <StudioButton
              label="Добавить фото"
              icon={Plus}
              disabled={toolbarDisabled}
              onClick={uploadPhoto}
            />
          </div>
        </div>
      </header>

      {/* Middle Workspace */}
      <div className="pointer-events-none relative z-10 flex min-h-0 flex-1 justify-between">
        {/* Left Tool Dock (48px) */}
        <nav className="pointer-events-auto flex w-12 shrink-0 flex-col items-center gap-2 border-r border-white/[0.12] bg-[#1C1C1E]/45 py-2 backdrop-blur-2xl backdrop-saturate-180">
          <StudioIconButton
            icon={Sparkles}
            label="Meitu"
            active={activeToolId === "meitu"}
            onClick={() => setActiveToolId("meitu")}
          />
        </nav>

        {/* Right Inspector (280px) */}
        <div className="pointer-events-auto flex h-full">
          <Inspector />
        </div>
      </div>

      {/* Bottom Filmstrip (96px) */}
      <div className="relative z-10">
        <Filmstrip />
      </div>
    </PhotoSelectionSurface>
  );
};
