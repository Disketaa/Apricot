import { useCopyReport } from "@shared/lib/useCopyReport";
import { StudioIconButton } from "@shared/ui";
import { Check, Copy } from "lucide-react";

import { latestDiagnostics } from "./projectDiagnostics";

export function CopyDiagnosticsAction() {
  const { copyStatus, copyReport } = useCopyReport();
  return (
    <StudioIconButton
      icon={copyStatus === "Скопировано" ? Check : Copy}
      label={copyStatus || "Копировать диагностику"}
      variant="ghost"
      disabled={!latestDiagnostics()}
      onClick={() => {
        const batch = latestDiagnostics();
        if (batch) copyReport(batch.report());
      }}
    />
  );
}
