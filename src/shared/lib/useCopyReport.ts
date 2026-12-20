import { useState } from "react";

export function useCopyReport() {
  const [copyStatus, setCopyStatus] = useState("");
  const copyReport = (report: string) => {
    void navigator.clipboard.writeText(report).then(
      () => {
        setCopyStatus("Скопировано");
        window.setTimeout(() => setCopyStatus(""), 2000);
      },
      () => setCopyStatus("Не удалось скопировать")
    );
  };
  return { copyStatus, setCopyStatus, copyReport };
}
