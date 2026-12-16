import React, { useEffect, useRef, useState } from "react";

// Keep in sync with the `screen-leave` animation duration in index.css.
const LEAVE_MS = 60;

/**
 * Shared animated switch between screens (tabs, list/detail views).
 * Plays the leave animation on the current content, then swaps to the
 * content for the new `screenKey` and plays the enter animation.
 */
export const StudioScreenTransition: React.FC<{
  screenKey: string;
  className?: string;
  children: React.ReactNode;
}> = ({ screenKey, className, children }) => {
  const [shown, setShown] = useState({ key: screenKey, node: children });
  const [leaving, setLeaving] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const latest = useRef({ key: screenKey, node: children });
  latest.current = { key: screenKey, node: children };
  useEffect(
    () => () => {
      if (timer.current !== null) clearTimeout(timer.current);
    },
    []
  );
  useEffect(() => {
    if (screenKey === shown.key || timer.current !== null) return;
    setLeaving(true);
    const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    timer.current = setTimeout(
      () => {
        timer.current = null;
        setShown({ key: latest.current.key, node: latest.current.node });
        setLeaving(false);
      },
      reducedMotion ? 0 : LEAVE_MS
    );
  }, [screenKey, shown.key]);
  return (
    <div
      key={shown.key}
      className={`screen-transition ${leaving ? "screen-transition--leaving" : "screen-transition--entering"} ${className ?? ""}`}
    >
      {leaving ? shown.node : children}
    </div>
  );
};
