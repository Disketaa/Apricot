interface StudioTimedProgressProps {
  durationMs: number;
  percent?: number;
  indeterminate?: boolean;
  label?: string;
}

export const StudioTimedProgress = ({
  durationMs,
  percent,
  indeterminate = false,
  label,
}: StudioTimedProgressProps) => {
  const validPercent =
    typeof percent === "number" && Number.isFinite(percent) && percent >= 0 && percent <= 100
      ? percent
      : undefined;
  const reliablePercent = indeterminate ? undefined : validPercent;
  const isIndeterminate =
    indeterminate ||
    (percent !== undefined && validPercent === undefined) ||
    (label !== undefined && reliablePercent === undefined);

  return (
    <div
      className={`studio-timed-progress ${isIndeterminate ? "studio-timed-progress--indeterminate" : ""}`}
      role={label ? "progressbar" : undefined}
      aria-label={label}
      aria-valuemin={label ? 0 : undefined}
      aria-valuemax={label ? 100 : undefined}
      aria-valuenow={reliablePercent ?? undefined}
      aria-valuetext={label && reliablePercent === undefined ? "Обработка продолжается" : undefined}
      aria-hidden={label ? undefined : true}
    >
      <div
        style={
          reliablePercent !== undefined
            ? { animation: "none", transform: `scaleX(${reliablePercent / 100})` }
            : { animationDuration: `${durationMs}ms` }
        }
      />
    </div>
  );
};
