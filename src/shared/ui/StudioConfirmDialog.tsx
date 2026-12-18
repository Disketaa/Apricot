import React, { useEffect, useRef } from "react";
import { createPortal } from "react-dom";

import { StudioButton } from "./StudioButton";

interface Props {
  title: string;
  description: string;
  error?: string;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
  confirmLabel?: string;
  busyLabel?: string;
}

export const StudioConfirmDialog: React.FC<Props> = ({
  title,
  description,
  error,
  busy,
  onCancel,
  onConfirm,
  confirmLabel = "Удалить",
  busyLabel = "Удаление...",
}) => {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    ref.current?.showModal();
    return () => {
      ref.current?.close();
    };
  }, []);
  return createPortal(
    <dialog
      ref={ref}
      aria-labelledby="confirm-title"
      aria-describedby="confirm-description"
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) onCancel();
      }}
      className="studio-dialog m-auto w-[400px] max-w-[calc(100vw-32px)] rounded-xl border border-white/10 bg-[#1C1C1E] p-6 text-white shadow-2xl backdrop:bg-black/70"
    >
      <h2 id="confirm-title" className="text-base font-medium">
        {title}
      </h2>
      <p id="confirm-description" className="mt-3 break-words text-sm leading-5 text-white/60">
        {description}
      </p>
      {error && (
        <p role="alert" className="mt-3 break-words text-xs text-red-400">
          {error}
        </p>
      )}
      <div className="mt-6 flex gap-2">
        <StudioButton label="Отмена" variant="secondary" disabled={busy} onClick={onCancel} />
        <StudioButton
          label={busy ? busyLabel : confirmLabel}
          variant="destructive"
          disabled={busy}
          onClick={onConfirm}
        />
      </div>
    </dialog>,
    document.body
  );
};
