import "./wait.css";

import type { ActionWait, WaitRegion } from "@shared/lib/tauri";
import { DESIGN_TOKENS } from "@shared/tokens/designTokens";
import { STUDIO_ACCENTS } from "@shared/tokens/studioAccent";
import { StudioInfoPopover, StudioKnob } from "@shared/ui";
import { Repeat2, Timer } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { MAX_ADAPTIVE_TIMEOUT_MS, minTimeout } from "./macroModel";
const modes = [
  { value: "immediate", label: "Сразу" },
  { value: "fixed", label: "Задержка" },
  { value: "change", label: "До изменения" },
  { value: "result", label: "До результата" },
] satisfies { value: ActionWait["mode"]; label: string }[];
export const waitLabel = (wait?: ActionWait) =>
  modes.find((m) => m.value === wait?.mode)?.label ?? "Сразу";
export const seconds = (n: number) =>
  (n / 1000).toLocaleString("ru-RU", { maximumFractionDigits: 2 }) + "\u00A0с";
export function WaitInfo({ wait }: { wait: ActionWait }) {
  const adaptive = wait.mode === "change" || wait.mode === "result";
  const count = wait.retryCount ?? 0;
  const accent = wait.mode === "change" ? "sky" : wait.mode === "result" ? "mint" : "apricot";
  return (
    <StudioInfoPopover label="Как работает ожидание после действия">
      <div
        className="flex items-center gap-2 font-medium"
        style={{ color: STUDIO_ACCENTS[accent] }}
      >
        <span className="size-2 rounded-full bg-current" />
        {waitLabel(wait)}
      </div>
      <p className="mt-2 tabular-nums">
        {wait.mode === "immediate" && "Следующий шаг начнётся сразу."}
        {wait.mode === "fixed" && <>Следующий шаг через&nbsp;{seconds(wait.fixedMs)}.</>}
        {wait.mode === "change" && "Как только картинка в рамке изменится, начнётся следующий шаг."}
        {wait.mode === "result" && (
          <>
            Сначала жду изменения в рамке. Потом — {seconds(wait.stabilityMs)} без новых изменений.
          </>
        )}
      </p>
      {adaptive && (
        <div
          className="mt-3 space-y-2 border-t pt-3 tabular-nums"
          style={{
            borderColor: DESIGN_TOKENS.colors.divider,
            color: DESIGN_TOKENS.colors.textSecondary,
          }}
        >
          {count > 0 ? (
            <p>
              Пока область не меняется, повторяю действие с интервалом{" "}
              <strong className="font-medium" style={{ color: STUDIO_ACCENTS[accent] }}>
                {seconds(wait.retryIntervalMs ?? 2000)}
              </strong>
              . Максимум повторов&nbsp;—&nbsp;{count}.
              {wait.mode === "result" && " Во время стабилизации повторов нет."}
            </p>
          ) : (
            <p>
              Повторы выключены. Потяните число рядом со значком повтора вверх, чтобы включить их.
            </p>
          )}
          <p>
            Общее время ожидания — {seconds(wait.timeoutMs)}. Если за это время условие не
            выполнится, сценарий остановится.
          </p>
        </div>
      )}
    </StudioInfoPopover>
  );
}

export function RetryControls({
  wait,
  change,
  disabled,
}: {
  wait: ActionWait;
  change: (w: ActionWait) => void;
  disabled: boolean;
}) {
  const adaptive = wait.mode === "change" || wait.mode === "result";
  const count = wait.retryCount ?? 0;
  const interval = wait.retryIntervalMs ?? 2000;
  return (
    <div
      inert={!adaptive}
      className={`grid shrink-0 motion-safe:transition-[grid-template-rows,grid-template-columns,opacity] duration-[180ms] ease-out ${adaptive ? "grid-cols-[1fr] grid-rows-[1fr]" : "grid-cols-[0fr] grid-rows-[0fr] opacity-0"}`}
      style={{ color: DESIGN_TOKENS.colors.textSecondary }}
    >
      <div className="min-h-0 min-w-0 overflow-hidden">
        <div className="flex w-max items-center gap-2 px-2">
          <StudioKnob
            inline={{ icon: <Repeat2 size={16} strokeWidth={1.5} />, text: count + "×" }}
            label="Сколько раз повторить действие, если область не меняется. 0 — без повторов"
            value={count}
            max={10}
            step={1}
            disabled={disabled}
            onChange={(retryCount) => change({ ...wait, retryCount })}
          />
          <StudioKnob
            inline={{ icon: <Timer size={16} strokeWidth={1.5} />, text: seconds(interval) }}
            label="Сколько ждать изменения перед каждым повтором в пределах общего времени ожидания"
            value={interval}
            min={500}
            max={5000}
            step={500}
            disabled={disabled || !count}
            onChange={(retryIntervalMs) => change({ ...wait, retryIntervalMs })}
          />
        </div>
      </div>
    </div>
  );
}

export function WaitKnob({ wait, change }: { wait: ActionWait; change: (w: ActionWait) => void }) {
  const adaptive = wait.mode === "change" || wait.mode === "result";
  return (
    <StudioKnob
      label={adaptive ? "Ждать не дольше" : "Задержка"}
      accent={wait.mode === "change" ? "sky" : wait.mode === "result" ? "mint" : "apricot"}
      value={adaptive ? wait.timeoutMs : wait.mode === "fixed" ? wait.fixedMs : 0}
      min={adaptive ? minTimeout(wait) : 0}
      max={adaptive ? MAX_ADAPTIVE_TIMEOUT_MS : 30000}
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
const clamp = (n: number, max = 1) => Math.min(max, Math.max(0, n));
export function Area({
  ratio,
  mode,
  initial,
  finish,
  post,
  progress,
  retry,
  confirmed,
  completed,
  quiet,
}: {
  ratio: number;
  mode?: ActionWait["mode"];
  initial?: WaitRegion;
  finish?: (r?: WaitRegion) => void;
  post?: boolean;
  progress?: number;
  retry?: number;
  confirmed?: boolean;
  completed?: boolean;
  quiet?: boolean;
}) {
  const [draft, set] = useState(initial);
  const box = finish ? draft : initial;
  const label = completed ? "Готово" : confirmed ? "Стабилизация" : "Жду";
  const original = useRef(initial);
  const outside = useRef(false);
  const drag = useRef<((x: number, y: number) => void) | null>(null);
  useEffect(() => {
    if (!finish) return;
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        if (original.current) finish(original.current);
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
          color: mode === "result" ? STUDIO_ACCENTS.mint : STUDIO_ACCENTS.sky,
        }}
        className="relative touch-none overflow-hidden cursor-crosshair"
        onPointerDown={(e) => {
          const [a, b] = point(e);
          e.currentTarget.setPointerCapture(e.pointerId);
          const handle = (e.target as HTMLElement).dataset.handle;
          outside.current = !handle;
          if (handle === "move" && box) {
            drag.current = (x, y) =>
              set({
                ...box,
                x: clamp(box.x + x - a, 1 - box.width),
                y: clamp(box.y + y - b, 1 - box.height),
              });
            return;
          }
          if (box && handle && handle.length === 1) {
            drag.current = (x, y) => {
              if (handle === "n" || handle === "s") {
                const edge = handle === "n" ? box.y + box.height : box.y;
                set({ ...box, y: Math.min(edge, y), height: Math.abs(edge - y) });
              } else {
                const edge = handle === "w" ? box.x + box.width : box.x;
                set({ ...box, x: Math.min(edge, x), width: Math.abs(edge - x) });
              }
            };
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
        onPointerUp={() => {
          if (!drag.current) return;
          if (outside.current && box === initial) {
            finish?.();
            drag.current = null;
            return;
          }
          if (box && box.width >= 0.01 && box.height >= 0.01) finish?.(box);
          else set(initial);
          drag.current = null;
        }}
        onPointerCancel={() => set(initial)}
        onLostPointerCapture={() => {
          drag.current = null;
        }}
      >
        {box && (
          <div
            data-handle="move"
            data-quiet={quiet || undefined}
            data-confirmed={confirmed || undefined}
            className="wait-region absolute cursor-move"
            style={{
              left: box.x * 100 + "%",
              top: box.y * 100 + "%",
              width: box.width * 100 + "%",
              height: box.height * 100 + "%",
              boxShadow: finish ? "0 0 0 100vmax " + colors.canvas + "55" : undefined,
            }}
          >
            {!!retry && (
              <span key={retry} className="wait-retry pointer-events-none absolute inset-0" />
            )}
            <svg
              className="absolute inset-0 pointer-events-none size-full overflow-visible"
              aria-hidden="true"
            >
              <rect
                width="100%"
                height="100%"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeDasharray="8 4"
              />
            </svg>
            {!quiet && (
              <div className="wait-badge-anchor pointer-events-none absolute inset-0">
                <span
                  className="wait-badge"
                  role="status"
                  aria-label={label}
                  style={{ backgroundColor: colors.canvas + "A6" }}
                >
                  <span
                    style={{ color: `color-mix(in srgb, currentColor 60%, ${colors.textPrimary})` }}
                  >
                    {label}
                  </span>
                  <span aria-hidden="true">{confirmed ? "✓" : "•••"}</span>
                </span>
              </div>
            )}
            {finish ? (
              ["nw", "n", "ne", "e", "se", "s", "sw", "w"].map((h) => (
                <span
                  key={h}
                  data-handle={h}
                  className="absolute size-3 rounded-full bg-current"
                  style={{
                    cursor: h + "-resize",
                    left: h.includes("w") ? 0 : h.includes("e") ? "100%" : "50%",
                    top: h.includes("n") ? 0 : h.includes("s") ? "100%" : "50%",
                    transform: "translate(-50%,-50%)",
                  }}
                />
              ))
            ) : (
              <div
                className="h-1 origin-left bg-current motion-safe:transition-transform motion-safe:duration-200 ease-linear"
                style={{ transform: "scaleX(" + (progress ?? 0) + ")" }}
              />
            )}
          </div>
        )}
      </div>
      {finish && post && (
        <span
          className="absolute top-2 pointer-events-none rounded p-1 text-xs"
          style={{ background: colors.panel }}
        >
          Снимок после действия
        </span>
      )}
    </div>
  );
}

export function WaitTransition({ children }: { children: React.ReactNode }) {
  const [leaving, setLeaving] = useState<React.ReactNode>(null);
  useEffect(() => {
    if (children) setLeaving(children);
    else if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) setLeaving(null);
  }, [children]);
  if (!children && !leaving) return null;
  return (
    <div
      className="wait-overlay absolute inset-0 z-30 pointer-events-none"
      data-open={!!children}
      inert={!children}
      onTransitionEnd={(e) => {
        if (!children && e.target === e.currentTarget && e.propertyName === "opacity")
          setLeaving(null);
      }}
    >
      {children || leaving}
    </div>
  );
}
