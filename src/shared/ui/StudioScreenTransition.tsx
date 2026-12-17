import React, { useLayoutEffect, useRef, useState } from "react";

// Keep in sync with the exit fade in index.css.
const FADE_OUT_MS = 120;

export const StudioScreenTransition: React.FC<{
  screenKey: string;
  className?: string;
  children: React.ReactNode;
}> = ({ screenKey, className, children }) => {
  const [shown, setShown] = useState({ key: screenKey, animateEntry: false });
  const leaving = screenKey !== shown.key;
  const visibleScreen = useRef({ className, children });
  const pendingKey = useRef(screenKey);

  useLayoutEffect(() => {
    pendingKey.current = screenKey;
    // Keep the latest committed content mounted while its exit fade runs.
    if (!leaving) visibleScreen.current = { className, children };
  }, [screenKey, className, children, leaving]);

  useLayoutEffect(() => {
    if (!leaving) return;
    const showPendingScreen = () => setShown({ key: pendingKey.current, animateEntry: true });
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      showPendingScreen();
      return;
    }
    const timer = setTimeout(showPendingScreen, FADE_OUT_MS);
    return () => clearTimeout(timer);
  }, [leaving]);

  const screen = leaving ? visibleScreen.current : { className, children };
  const phaseClass = leaving
    ? "screen-transition--leaving"
    : shown.animateEntry
      ? "screen-transition--entering"
      : "";

  return (
    <div
      key={shown.key}
      inert={leaving}
      className={`screen-transition ${phaseClass} ${screen.className ?? ""}`}
    >
      {screen.children}
    </div>
  );
};
