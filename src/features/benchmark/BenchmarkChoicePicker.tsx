import type { StudioAccent } from "@shared/tokens/studioAccent";
import { StudioButton, StudioDialog, StudioTextInput } from "@shared/ui";
import { ChevronDown, type LucideIcon } from "lucide-react";
import { type KeyboardEvent, useEffect, useRef, useState } from "react";

export interface BenchmarkChoice {
  id: string;
  name: string;
  icon: LucideIcon;
  accent?: StudioAccent;
}

interface Props {
  choices: BenchmarkChoice[];
  selectedId: string | null;
  emptyText: string;
  dialogTitle: string;
  disabled: boolean;
  tiles?: boolean;
  onSelect: (id: string | null) => void;
}

const INLINE_LIMIT = 3;
const fold = (text: string) => text.normalize("NFC").toLocaleLowerCase("ru");

export function BenchmarkChoicePicker({
  choices,
  selectedId,
  emptyText,
  dialogTitle,
  disabled,
  tiles = false,
  onSelect,
}: Props) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLDivElement>(null);
  const restoreFocus = useRef(false);
  const overflow = choices.length > INLINE_LIMIT;
  const selected = choices.find((choice) => choice.id === selectedId);
  const inline = overflow ? (selected ? [selected] : []) : choices;

  useEffect(() => {
    if (disabled || !overflow) setOpen(false);
  }, [disabled, overflow]);

  useEffect(() => {
    if (open || !restoreFocus.current) return;
    restoreFocus.current = false;
    trigger.current?.querySelector("button")?.focus({ preventScroll: true });
  }, [open]);

  function close() {
    restoreFocus.current = true;
    setOpen(false);
  }

  if (!choices.length) return <p className="text-xs text-white/50">{emptyText}</p>;

  return (
    <div className="flex min-w-0 flex-wrap gap-2">
      {inline.map((choice) => {
        const active = selectedId === choice.id;
        return (
          <div
            key={choice.id}
            title={choice.name}
            className={
              tiles ? "w-20 max-w-full" : overflow ? "min-w-0 max-w-52" : "min-w-0 max-w-full"
            }
          >
            <StudioButton
              label={choice.name}
              icon={choice.icon}
              accent={choice.accent}
              active={active}
              pressed={active}
              muted={!active}
              tile={tiles}
              variant="secondary"
              disabled={disabled}
              onClick={() => onSelect(active ? null : choice.id)}
            />
          </div>
        );
      })}
      {overflow && !selected ? (
        <span className="flex h-8 items-center rounded-lg border border-white/[0.08] px-3 text-xs text-white/50">
          Не выбрано
        </span>
      ) : null}
      {overflow ? (
        <div ref={trigger} className="shrink-0">
          <StudioButton
            label={`Все ${choices.length}`}
            description={dialogTitle}
            icon={ChevronDown}
            variant="secondary"
            disabled={disabled}
            onClick={() => setOpen(true)}
          />
        </div>
      ) : null}
      {open && overflow && !disabled ? (
        <SearchChoices
          choices={choices}
          selectedId={selectedId}
          title={dialogTitle}
          onSelect={(id) => {
            onSelect(id);
            close();
          }}
          onClose={close}
        />
      ) : null}
    </div>
  );
}

function SearchChoices({
  choices,
  selectedId,
  title,
  onSelect,
  onClose,
}: {
  choices: BenchmarkChoice[];
  selectedId: string | null;
  title: string;
  onSelect: (id: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState("");
  const buttons = useRef(new Map<string, HTMLButtonElement>());
  const term = fold(query.trim());
  const filtered = term ? choices.filter((choice) => fold(choice.name).includes(term)) : choices;

  function handleKeys(event: KeyboardEvent<HTMLDivElement>) {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
      return;
    }
    if (!filtered.length) return;
    const searchFocused = event.target instanceof HTMLInputElement;
    if (event.key === "Enter" && searchFocused) {
      event.preventDefault();
      onSelect(filtered[0].id);
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;

    const current = filtered.findIndex((choice) => buttons.current.get(choice.id) === event.target);
    if (!searchFocused && current < 0) return;
    event.preventDefault();
    const direction = event.key === "ArrowDown" ? 1 : -1;
    const next =
      current < 0
        ? direction > 0
          ? 0
          : filtered.length - 1
        : (current + direction + filtered.length) % filtered.length;
    buttons.current.get(filtered[next].id)?.focus();
  }

  return (
    <StudioDialog title={title} onCancel={onClose}>
      <div role="group" aria-label="Поиск и выбор" onKeyDown={handleKeys}>
        <label className="flex flex-col gap-1 text-xs text-white/60">
          Поиск по имени
          <StudioTextInput
            value={query}
            onChange={setQuery}
            placeholder="Начните вводить название"
          />
        </label>
        {filtered.length ? (
          <ul className="mt-3 max-h-[min(42vh,18rem)] space-y-1 overflow-y-auto p-1">
            {filtered.map((choice) => {
              const selected = choice.id === selectedId;
              return (
                <li
                  key={choice.id}
                  title={choice.name}
                  ref={(row) => {
                    const button = row?.querySelector("button");
                    if (button) buttons.current.set(choice.id, button);
                    else buttons.current.delete(choice.id);
                  }}
                >
                  <StudioButton
                    label={choice.name}
                    icon={choice.icon}
                    accent={choice.accent}
                    active={selected}
                    pressed={selected}
                    muted={!selected}
                    variant="secondary"
                    alignLeft
                    onClick={() => onSelect(choice.id)}
                  />
                </li>
              );
            })}
          </ul>
        ) : (
          <p className="px-1 pt-3 text-xs text-white/50" role="status">
            Ничего не найдено.
          </p>
        )}
      </div>
    </StudioDialog>
  );
}
