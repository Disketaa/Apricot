import { StudioIconButton } from "@shared/ui";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, Square, X } from "lucide-react";
import React, { useEffect, useState } from "react";

import logoUrl from "../../src-tauri/icons/32x32.png";

const appWindow = getCurrentWindow();

const dragRegionProps = {
  "data-tauri-drag-region": "",
} as const;

export const Titlebar: React.FC = () => {
  const [isMaximized, setIsMaximized] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);

  useEffect(() => {
    let disposed = false;
    const syncWindowState = () => {
      void appWindow.isMaximized().then((value) => {
        if (!disposed) setIsMaximized(value);
      });
      void appWindow.isFullscreen().then((value) => {
        if (!disposed) setIsFullscreen(value);
      });
    };
    syncWindowState();
    const unlistenPromise = appWindow.onResized(syncWindowState);

    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "F11") return;
      event.preventDefault();
      void appWindow.isFullscreen().then((value) => {
        void appWindow.setFullscreen(!value);
      });
    };
    window.addEventListener("keydown", handleKeyDown);

    return () => {
      disposed = true;
      window.removeEventListener("keydown", handleKeyDown);
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  const dragSide = (children: React.ReactNode, align: "start" | "end") => (
    <div className={`flex min-w-0 ${align === "end" ? "justify-end" : ""}`} {...dragRegionProps}>
      {children}
      <div className="min-w-0 flex-1" {...dragRegionProps} />
    </div>
  );

  return (
    <div
      inert={isFullscreen}
      className={`relative z-30 shrink-0 overflow-hidden transition-all duration-200 ease-in-out motion-reduce:transition-none ${
        isFullscreen ? "h-0 px-0 pt-0 pointer-events-none" : "h-12 px-2 pt-2"
      }`}
    >
      <header
        className={`grid h-10 select-none grid-cols-[minmax(max-content,1fr)_auto_minmax(max-content,1fr)] items-center rounded-xl border border-white/[0.08] bg-[#1C1C1E]/45 backdrop-blur-2xl backdrop-saturate-180 transition-[transform,opacity] duration-200 ease-in-out motion-reduce:transition-none ${
          isFullscreen ? "-translate-y-full opacity-0" : "translate-y-0 opacity-100"
        }`}
        {...dragRegionProps}
        onDoubleClick={(event) => {
          if ((event.target as HTMLElement).closest("button")) return;
          void appWindow.toggleMaximize();
        }}
      >
        {dragSide(
          <div className="flex shrink-0 items-center gap-2 px-2">
            <img src={logoUrl} alt="" className="h-4 w-4" draggable={false} />
            <span className="text-xs font-medium text-white/80">Apricot</span>
          </div>,
          "start"
        )}

        <div className="flex items-center gap-1 px-1">
          <StudioIconButton
            icon={Minus}
            label="Свернуть"
            variant="ghost"
            className="w-11 hover:bg-white/10 active:bg-white/10"
            onClick={() => {
              void appWindow.minimize();
            }}
          />
          <StudioIconButton
            icon={isMaximized ? Copy : Square}
            label={isMaximized ? "Восстановить" : "Развернуть"}
            variant="ghost"
            className="w-11 hover:bg-white/10 active:bg-white/10"
            onClick={() => {
              void appWindow.toggleMaximize();
            }}
          />
          <StudioIconButton
            icon={X}
            label="Закрыть"
            variant="ghost"
            className="w-11 hover:bg-[#B91C1C] hover:text-white active:bg-[#DC2626] active:text-white"
            onClick={() => {
              void appWindow.close();
            }}
          />
        </div>

        {dragSide(null, "end")}
      </header>
    </div>
  );
};
