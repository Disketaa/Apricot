import "./wait.css";

import type { ActionWait, WaitRegion } from "@shared/lib/tauri";
import { DESIGN_TOKENS } from "@shared/tokens/designTokens";
import {
  StudioButton,
  StudioKnob,
  StudioSection,
  StudioSegmentedControl,
  StudioSlider,
} from "@shared/ui";
import { useEffect, useRef, useState } from "react";

import { minTimeout } from "./macroModel";
const modes = [
  { value: "immediate", label: "Сразу" },
  { value: "fixed", label: "Задержка" },
  { value: "change", label: "До изменения" },
  { value: "result", label: "До результата" },
] satisfies { value: ActionWait["mode"]; label: string }[];
export const waitLabel = (wait?: ActionWait) =>
  modes.find((m) => m.value === wait?.mode)?.label ?? "Сразу";
export const seconds = (n: number) =>
  (n / 1000).toLocaleString("ru-RU", { maximumFractionDigits: 2 }) + " с";
export function WaitKnob({ wait, change }: { wait: ActionWait; change: (w: ActionWait) => void }) {
  const adaptive = wait.mode === "change" || wait.mode === "result";
  return (
    <StudioKnob
      label={adaptive ? "Ждать не дольше" : "Задержка"}
      accent={wait.mode === "change" ? "sky" : wait.mode === "result" ? "mint" : "apricot"}
      value={adaptive ? wait.timeoutMs : wait.mode === "fixed" ? wait.fixedMs : 0}
      min={adaptive ? minTimeout(wait) : 0}
      max={adaptive ? 15000 : 30000}
      step={adaptive ? 1000 : 250}
      onChange={(value) =>
        change(
          adaptive
            ? { ...wait, timeoutMs: value }
            : { ...wait, fixedMs: value, mode: value ? "fixed" : "immediate" }
        )
      }
    />
  );
}
export function WaitEditor({
  wait,
  change,
  select,
  available,
}: {
  wait: ActionWait;
  change: (w: ActionWait) => void;
  select: () => void;
  available: boolean;
}) {
  return (
    <StudioSection title="Ожидание после действия">
      <div className="overflow-x-auto">
        <StudioSegmentedControl
          options={modes}
          value={wait.mode}
          onChange={(mode) =>
            change({
              ...wait,
              mode,
              fixedMs: mode === "fixed" && !wait.fixedMs ? 1000 : wait.fixedMs,
            })
          }
        />
      </div>
      <div key={wait.mode} className="wait-enter grid gap-2 text-xs">
        {(wait.mode === "change" || wait.mode === "result") && (
          <>
            <p>
              {wait.mode === "change"
                ? "Продолжить, когда выбранная область изменится."
                : "Продолжить, когда выбранная область изменится и перестанет обновляться."}
            </p>
            <StudioButton label="Выбрать область" disabled={!available} onClick={select} />
            {!available ? (
              <p>Для выбора нужен снимок действия или живое превью.</p>
            ) : (
              !wait.region && <p>Перед запуском выберите область.</p>
            )}
            {wait.mode === "result" && (
              <StudioSlider
                label="Без изменений"
                min={300}
                max={3000}
                step={100}
                defaultValue={1500}
                unit=" мс"
                value={wait.stabilityMs}
                onChange={(stabilityMs) => change({ ...wait, stabilityMs })}
              />
            )}
            <p className="tabular-nums">
              Регулятор слева задаёт предел ожидания · {seconds(wait.timeoutMs)}
            </p>
          </>
        )}
      </div>
    </StudioSection>
  );
}
const clamp = (n: number, max = 1) => Math.min(max, Math.max(0, n));
export function Area({
  ratio,
  initial,
  finish,
  post,
  progress,
}: {
  ratio: number;
  initial?: WaitRegion;
  finish?: (r?: WaitRegion) => void;
  post?: boolean;
  progress?: number;
}) {
  const [box, set] = useState<WaitRegion | undefined>(() => {
    if (initial || !finish) return initial;
    const width = 0.5 * Math.min(1, 1 / ratio);
    const height = width * ratio;
    return { x: (1 - width) / 2, y: (1 - height) / 2, width, height };
  });
  const drag = useRef<((x: number, y: number) => void) | null>(null);
  useEffect(() => {
    if (!finish) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        finish();
      }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [finish]);
  const point = (e: React.PointerEvent<HTMLDivElement>) => {
    const b = e.currentTarget.getBoundingClientRect();
    return [clamp((e.clientX - b.left) / b.width), clamp((e.clientY - b.top) / b.height)] as const;
  };
  const colors = DESIGN_TOKENS.colors;
  return (
    <div
      className={
        "wait-enter absolute inset-0 z-30 grid place-items-center " +
        (finish ? "pointer-events-auto" : "pointer-events-none")
      }
      style={{ containerType: "size" }}
    >
      <div
        style={{
          width: "min(100cqw," + 100 * ratio + "cqh)",
          aspectRatio: ratio,
          color: colors.accent,
        }}
        className="relative touch-none overflow-hidden cursor-crosshair"
        onPointerDown={(e) => {
          const [a, b] = point(e);
          e.currentTarget.setPointerCapture(e.pointerId);
          const handle = (e.target as HTMLElement).dataset.handle;
          if (handle === "move" && box) {
            drag.current = (x, y) =>
              set({
                ...box,
                x: clamp(box.x + x - a, 1 - box.width),
                y: clamp(box.y + y - b, 1 - box.height),
              });
            return;
          }
          const left = handle && box ? box.x + (handle.includes("w") ? box.width : 0) : a;
          const top = handle && box ? box.y + (handle.includes("n") ? box.height : 0) : b;
          drag.current = (x, y) =>
            set({
              x: Math.min(left, x),
              y: Math.min(top, y),
              width: Math.abs(left - x),
              height: Math.abs(top - y),
            });
        }}
        onPointerMove={(e) => drag.current?.(...point(e))}
        onLostPointerCapture={() => {
          drag.current = null;
        }}
      >
        {box && (
          <div
            data-handle="move"
            className={
              "wait-enter absolute cursor-move border-2 " +
              (!finish && !progress ? "wait-observing" : "")
            }
            style={{
              left: box.x * 100 + "%",
              top: box.y * 100 + "%",
              width: box.width * 100 + "%",
              height: box.height * 100 + "%",
              boxShadow: finish ? "0 0 0 100vmax " + colors.canvas + "99" : undefined,
            }}
          >
            {finish ? (
              ["nw", "ne", "sw", "se"].map((h) => (
                <span
                  key={h}
                  data-handle={h}
                  className="absolute size-3 rounded-full bg-current"
                  style={{
                    cursor: h + "-resize",
                    left: h.includes("w") ? 0 : "100%",
                    top: h.includes("n") ? 0 : "100%",
                    transform: "translate(-50%,-50%)",
                  }}
                />
              ))
            ) : (
              <div
                className="h-1 bg-current motion-safe:transition-all"
                style={{ width: 100 * (progress ?? 0) + "%" }}
              />
            )}
          </div>
        )}
      </div>
      {finish && (
        <>
          <span
            className="pointer-events-none absolute top-2 rounded p-2 text-xs"
            style={{ background: colors.panel }}
          >
            Выделите область, изменения которой нужно отслеживать
            {post && " · Снимок после действия"}
          </span>
          <div className="absolute bottom-2 flex gap-2">
            <StudioButton label="Отмена" onClick={() => finish()} />
            <StudioButton
              label="Применить"
              disabled={!box || box.width * 1000 < 1 || box.height * 1000 < 1}
              onClick={() => finish(box)}
            />
          </div>
        </>
      )}
    </div>
  );
}

export function WaitTransition({
  children,
  overlay = false,
}: {
  children: React.ReactNode;
  overlay?: boolean;
}) {
  const [leaving, setLeaving] = useState<React.ReactNode>(null);
  useEffect(() => {
    if (children) setLeaving(children);
    else if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) setLeaving(null);
  }, [children]);
  if (!children && !leaving) return null;
  return (
    <div
      className={overlay ? "wait-overlay absolute inset-0 z-30 pointer-events-none" : "wait-fold"}
      data-open={!!children}
      inert={!children}
      onTransitionEnd={(e) => {
        if (!children && e.target === e.currentTarget && e.propertyName === "opacity")
          setLeaving(null);
      }}
    >
      <div className={overlay ? "contents" : "min-h-0 overflow-hidden"}>{children || leaving}</div>
    </div>
  );
}
