import type { StudioAccent } from "@shared/tokens/studioAccent";
import { StudioButton, StudioTextInput } from "@shared/ui";
import type { LucideIcon } from "lucide-react";
import { useState } from "react";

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
  disabled: boolean;
  onSelect: (id: string | null) => void;
}

const fold = (text: string) => text.normalize("NFC").toLocaleLowerCase("ru");

export function BenchmarkChoicePicker({
  choices,
  selectedId,
  emptyText,
  disabled,
  onSelect,
}: Props) {
  const [query, setQuery] = useState("");
  const searchable = choices.length > 12;
  const term = searchable ? fold(query.trim()) : "";
  const visible = term ? choices.filter((choice) => fold(choice.name).includes(term)) : choices;

  if (!choices.length) return <p className="text-xs text-white/50">{emptyText}</p>;

  return (
    <div className="flex h-full min-h-0 min-w-0 flex-col gap-2">
      {searchable && (
        <label className="shrink-0">
          <span className="sr-only">Поиск шаблонов</span>
          <StudioTextInput value={query} onChange={setQuery} placeholder="Поиск шаблонов" />
        </label>
      )}
      {visible.length ? (
        <ul
          className="grid min-h-0 max-h-56 content-start grid-cols-[repeat(auto-fill,6rem)] gap-2 overflow-y-auto p-0.5 @xl:max-h-none"
          aria-label="Шаблоны Meitu"
        >
          {visible.map((choice) => {
            const active = selectedId === choice.id;
            return (
              <li key={choice.id} className="min-w-0">
                <StudioButton
                  label={choice.name}
                  icon={choice.icon}
                  accent={choice.accent}
                  active={active}
                  pressed={active}
                  muted={!active}
                  tile
                  variant="secondary"
                  disabled={disabled}
                  onClick={() => onSelect(active ? null : choice.id)}
                />
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="text-xs text-white/50" role="status">
          Ничего не найдено.
        </p>
      )}
    </div>
  );
}
