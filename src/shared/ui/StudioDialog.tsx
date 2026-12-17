import { type MouseEvent, type ReactNode, useEffect, useId, useRef } from "react";
import { createPortal } from "react-dom";

interface Props {
  title: string;
  children: ReactNode;
  onCancel: () => void;
}

function isBackdrop(event: MouseEvent<HTMLDialogElement>) {
  if (event.target !== event.currentTarget) return false;
  const { left, top, right, bottom } = event.currentTarget.getBoundingClientRect();
  return (
    event.clientX < left || event.clientX >= right || event.clientY < top || event.clientY >= bottom
  );
}

export function StudioDialog({ title, children, onCancel }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const pressedBackdrop = useRef(false);
  const titleId = useId();
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);

  return createPortal(
    <dialog
      ref={ref}
      aria-labelledby={titleId}
      onPointerDown={(event) => {
        pressedBackdrop.current = event.isPrimary && event.button === 0 && isBackdrop(event);
      }}
      onClick={(event) => {
        if (pressedBackdrop.current && event.detail > 0 && isBackdrop(event)) onCancel();
        pressedBackdrop.current = false;
      }}
      onCancel={(event) => {
        event.preventDefault();
        onCancel();
      }}
      className="studio-dialog m-auto max-h-[calc(100vh-32px)] w-[440px] max-w-[calc(100vw-32px)] overflow-y-auto rounded-xl border border-white/10 bg-[#1C1C1E] p-5 text-white shadow-2xl backdrop:bg-black/70"
    >
      <h2 id={titleId} className="mb-4 text-base font-medium">
        {title}
      </h2>
      {children}
    </dialog>,
    document.body
  );
}
