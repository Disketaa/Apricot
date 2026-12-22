import { useCopyReport } from "@shared/lib/useCopyReport";
import { StudioButton } from "@shared/ui";
import { Check, Copy } from "lucide-react";

import { latestDiagnostics } from "./projectDiagnostics";

export function CopyDiagnosticsAction() {
  const { copyStatus, copyReport } = useCopyReport();
  return (
    <StudioButton
      icon={copyStatus === "Скопировано" ? Check : Copy}
      label={copyStatus || "Копировать диагностику"}
      variant="secondary"
      disabled={!latestDiagnostics()}
      onClick={() => {
        const batch = latestDiagnostics();
        if (batch) copyReport(batch.report());
      }}
    />
  );
}
