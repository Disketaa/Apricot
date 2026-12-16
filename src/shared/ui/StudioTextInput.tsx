import React, { useLayoutEffect, useRef, useState } from "react";

export const StudioTextInput: React.FC<{
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  plain?: boolean;
  onEnter?: () => void;
  onEscape?: () => void;
  onBlur?: () => void;
}> = ({ value, onChange, placeholder, plain, onEnter, onEscape, onBlur }) => {
  const inputRef = useRef<HTMLInputElement>(null);
  const mirrorRef = useRef<HTMLSpanElement>(null);
  const caretRef = useRef<HTMLSpanElement>(null);
  const [focused, setFocused] = useState(false);

  // WebView2 hides the native caret while text is selected, so draw our own.
  const syncCaret = () => {
    const input = inputRef.current;
    const mirror = mirrorRef.current;
    const caret = caretRef.current;
    if (!input || !mirror || !caret) return;
    const position =
      input.selectionDirection === "backward"
        ? (input.selectionStart ?? value.length)
        : (input.selectionEnd ?? value.length);
    mirror.textContent = value.slice(0, position);
    caret.style.left = `${mirror.getBoundingClientRect().width - input.scrollLeft}px`;
  };

  useLayoutEffect(() => {
    if (plain && focused) syncCaret();
  });

  const input = (
    <input
      ref={inputRef}
      autoFocus
      value={value}
      onChange={(event) => onChange(event.target.value)}
      onKeyDown={(event) => {
        if (event.key === "Enter") onEnter?.();
        if (event.key === "Escape") onEscape?.();
      }}
      onFocus={(event) => {
        setFocused(true);
        if (!plain) return;
        // Select everything but keep the caret at the end of the selection.
        event.currentTarget.setSelectionRange(0, event.currentTarget.value.length, "forward");
      }}
      onBlur={() => {
        setFocused(false);
        onBlur?.();
      }}
      onSelect={() => {
        if (plain) syncCaret();
      }}
      onClick={() => {
        if (plain) syncCaret();
      }}
      onKeyUp={() => {
        if (plain) syncCaret();
      }}
      placeholder={placeholder}
      className={
        plain
          ? "block w-full bg-transparent text-sm font-medium text-white caret-transparent outline-none"
          : "h-8 w-full rounded-lg bg-[#111113] px-3 text-sm text-white outline-none ring-1 ring-white/15 focus:ring-[#0A84FF]"
      }
    />
  );

  if (!plain) return input;

  return (
    <span className="relative block w-full">
      {input}
      <span
        ref={mirrorRef}
        aria-hidden
        className="invisible absolute left-0 top-0 whitespace-pre text-sm font-medium"
      />
      {focused && (
        <span
          ref={caretRef}
          aria-hidden
          className="studio-caret pointer-events-none absolute inset-y-0 left-0 w-px bg-[#0A84FF]"
        />
      )}
    </span>
  );
};
