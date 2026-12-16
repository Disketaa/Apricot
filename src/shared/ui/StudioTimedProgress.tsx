export const StudioTimedProgress = ({ durationMs }: { durationMs: number }) => (
  <div className="studio-timed-progress" aria-hidden="true">
    <div style={{ animationDuration: `${durationMs}ms` }} />
  </div>
);
