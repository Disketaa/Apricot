import { ProjectMacroPanel } from "@features/project-macros/ProjectMacroPanel";

export const Inspector = () => (
  <aside className="@container flex h-full w-full min-w-0 flex-col overflow-y-auto border-l border-white/[0.12] bg-[#1C1C1E]/45 backdrop-blur-2xl backdrop-saturate-180">
    <ProjectMacroPanel />
  </aside>
);
