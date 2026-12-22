import { testProcessingNotification } from "@shared/lib/tauri";
import { useCopyReport } from "@shared/lib/useCopyReport";
import { StudioButton } from "@shared/ui";
import { Bell, Check, Copy } from "lucide-react";
import { useState } from "react";

import { latestDiagnostics } from "./projectDiagnostics";

export function CopyDiagnosticsAction() {
  const { copyStatus, copyReport } = useCopyReport();
  const [testError, setTestError] = useState("");
  const copyAction = (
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
  if (!import.meta.env.DEV) return copyAction;

  return (
    <div className="flex items-center gap-2">
      {copyAction}
      <StudioButton
        icon={Bell}
        label="Тест уведомления"
        variant="secondary"
        onClick={() => {
          setTestError("");
          void testProcessingNotification().catch((error: unknown) => {
            setTestError(String(error));
          });
        }}
      />
      {testError && <span role="alert">Уведомление не отправлено: {testError}</span>}
    </div>
  );
}
