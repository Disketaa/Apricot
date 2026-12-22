import { readLatestProjectDiagnostic } from "@shared/lib/tauri";
import { useCopyReport } from "@shared/lib/useCopyReport";
import { StudioButton } from "@shared/ui";
import { Check, Copy } from "lucide-react";
import { useEffect, useState, useSyncExternalStore } from "react";

import { latestDiagnostics, subscribeDiagnostics } from "./projectDiagnostics";

export function CopyDiagnosticsAction() {
  const { copyStatus, copyReport } = useCopyReport();
  const live = useSyncExternalStore(subscribeDiagnostics, latestDiagnostics);
  const [stored, setStored] = useState<string | null>(null);
  const [loadError, setLoadError] = useState(false);
  useEffect(() => {
    let mounted = true;
    void readLatestProjectDiagnostic().then(
      (snapshot) => {
        if (mounted) setStored(snapshot?.report ?? null);
      },
      () => {
        if (mounted) setLoadError(true);
      }
    );
    return () => {
      mounted = false;
    };
  }, []);
  return (
    <StudioButton
      icon={copyStatus === "Скопировано" ? Check : Copy}
      label={copyStatus || (loadError && !live ? "Отчёт недоступен" : "Копировать диагностику")}
      variant="secondary"
      disabled={!live && stored === null}
      onClick={() => {
        const report = latestDiagnostics()?.report() ?? stored;
        if (report) copyReport(report);
      }}
    />
  );
}
