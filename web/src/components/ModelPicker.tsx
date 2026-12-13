import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";
import { Check, ChevronDown, Star } from "lucide-react";

import type { HarnessId, ModelInfo, ModelPolicy } from "../api";
import { modelsQuery, prefQuery, useSetPref } from "../queries";

type Favorites = Partial<Record<HarnessId, string[]>>;

/** Rows rendered at most; the search narrows long lists (pi knows hundreds). */
const MAX_ROWS = 150;

/**
 * Model dropdown for a harness: favorites first, then the harness's models by
 * group, with a search box. Starring a model makes it a favorite (per user,
 * stored on the server). "" means the default model: the one set in
 * Settings → Agents → Models, else the harness's own. When Settings limits the models,
 * only those are offered; `unrestricted` (used by Settings itself) shows all.
 */
export function ModelPicker({
  harness,
  value,
  onChange,
  id,
  unrestricted = false,
  placeholder,
}: {
  harness: HarnessId;
  value: string;
  onChange: (model: string) => void;
  id?: string;
  unrestricted?: boolean;
  /** Shown when `value` is "", instead of the default model's name. */
  placeholder?: string;
}) {
  const models = useQuery(modelsQuery(harness));
  const policyPref = useQuery(prefQuery<ModelPolicy>("model_policy"));
  const favPref = useQuery(prefQuery<Favorites>("model_favorites"));
  const setFav = useSetPref<Favorites>("model_favorites");
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const root = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);

  const policy = unrestricted ? undefined : policyPref.data?.[harness];
  const allowed = policy?.allowed?.length ? policy.allowed : null;
  const all = models.data ?? [];
  const byId = new Map(all.map((m) => [m.id, m]));
  const list = allowed ? allowed.map((m) => byId.get(m) ?? { id: m, label: m, group: "Allowed" }) : all;
  const favorites = (favPref.data?.[harness] ?? []).filter((f) => !allowed || allowed.includes(f));
  const nameOf = (m: string) => byId.get(m)?.label ?? m;
  const defaultLabel = policy?.default ? `Default (${nameOf(policy.default)})` : allowed ? `Default (${nameOf(allowed[0]!)})` : "Harness default";
  const current = value ? nameOf(value) : (placeholder ?? defaultLabel);

  useEffect(() => {
    if (!open) return;
    search.current?.focus();

    const onDown = (e: MouseEvent) => {
      if (!(e.target instanceof Node && root.current?.contains(e.target))) setOpen(false);
    };

    document.addEventListener("mousedown", onDown);

    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  const groups = useMemo(() => {
    const q = filter.trim().toLowerCase();
    const matches = (m: ModelInfo) => !q || m.id.toLowerCase().includes(q) || m.label.toLowerCase().includes(q);
    const favs = favorites.map((f) => byId.get(f) ?? { id: f, label: f, group: "" }).filter(matches);
    const out: [string, ModelInfo[]][] = favs.length ? [["Favorites", favs]] : [];
    let budget = MAX_ROWS;

    for (const m of list) {
      if (budget <= 0) break;

      if (!matches(m)) continue;
      budget -= 1;
      const group = out.find(([g]) => g === m.group);

      if (group) group[1].push(m);
      else out.push([m.group, [m]]);
    }

    return out;
    // byId derives from list.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [filter, list, favorites.join("\n")]);

  const choose = (model: string) => {
    onChange(model);
    setOpen(false);
    setFilter("");
  };

  const toggleFavorite = (model: string) => {
    const mine = favPref.data?.[harness] ?? [];
    const next = mine.includes(model) ? mine.filter((f) => f !== model) : [...mine, model];
    setFav.mutate({ ...favPref.data, [harness]: next });
  };

  const typed = filter.trim();
  // Typed names outside the list are only offered when any model is allowed.
  const exact = !!allowed || (typed && (byId.has(typed) || favorites.includes(typed)));

  return (
    <div ref={root}>
      <button
        type="button"
        id={id}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="flex h-10 w-full items-center gap-2 rounded-lg border border-line-strong bg-surface px-3 text-left text-fg outline-none focus:border-accent max-sm:h-11"
      >
        <span className={clsx("min-w-0 flex-1 truncate", value ? "font-mono text-[12.5px]" : "text-subtle")}>{current}</span>
        <ChevronDown size={14} className="shrink-0 text-subtle" aria-hidden="true" />
      </button>
      {open && (
        <div
          role="dialog"
          aria-label="Choose a model"
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              // Close the picker, not the surrounding dialog.
              e.preventDefault();
              e.stopPropagation();
              setOpen(false);
            }
          }}
          className="mt-1 flex max-h-96 flex-col overflow-hidden rounded-lg border border-line-strong bg-panel shadow-xl"
        >
          <input
            ref={search}
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                const first = groups[0]?.[1][0];

                if (typed && !exact && !first) choose(typed);
                else if (first) choose(first.id);
              }
            }}
            placeholder="Search models…"
            aria-label="Search models"
            className="h-10 shrink-0 border-b border-line bg-transparent px-3 text-fg outline-none placeholder:text-subtle"
          />
          <div className="min-h-0 overflow-auto py-1">
            {!placeholder && <Row label={defaultLabel} selected={!value} onSelect={() => choose("")} />}
            {models.isLoading && <p className="px-3 py-2 text-[12px] text-subtle">Loading models…</p>}
            {groups.map(([group, items]) => (
              <div key={group}>
                <p className="px-3 pt-2 pb-1 text-[11px] tracking-wide text-subtle">{group.toUpperCase()}</p>
                {items.map((m) => (
                  <Row
                    key={`${group}:${m.id}`}
                    label={m.label}
                    detail={m.label !== m.id && m.id !== `${m.group}/${m.label}` ? m.id : undefined}
                    selected={m.id === value}
                    favorite={favorites.includes(m.id)}
                    onSelect={() => choose(m.id)}
                    onToggleFavorite={() => toggleFavorite(m.id)}
                  />
                ))}
              </div>
            ))}
            {typed && !exact && (
              <Row label={`Use “${typed}”`} selected={false} onSelect={() => choose(typed)} onToggleFavorite={() => toggleFavorite(typed)} />
            )}
          </div>
        </div>
      )}
    </div>
  );
}

function Row({
  label,
  detail,
  selected,
  favorite,
  onSelect,
  onToggleFavorite,
}: {
  label: string;
  detail?: string;
  selected: boolean;
  favorite?: boolean;
  onSelect: () => void;
  onToggleFavorite?: () => void;
}) {
  return (
    <div className="flex items-center hover:bg-surface-2">
      <button type="button" onClick={onSelect} className="flex min-h-9 min-w-0 flex-1 items-center gap-2 px-3 py-1 text-left max-sm:min-h-11">
        <Check size={14} className={clsx("shrink-0 text-accent", !selected && "invisible")} aria-hidden="true" />
        <span className="flex min-w-0 flex-col">
          <span className="break-words text-fg-2">{label}</span>
          {detail && <span className="font-mono text-[11px] break-all text-subtle">{detail}</span>}
        </span>
      </button>
      {onToggleFavorite && (
        <button
          type="button"
          onClick={onToggleFavorite}
          aria-label={favorite ? `Remove ${label} from favorites` : `Add ${label} to favorites`}
          aria-pressed={!!favorite}
          className="flex size-9 shrink-0 items-center justify-center text-subtle hover:text-waiting"
        >
          <Star size={14} aria-hidden="true" className={clsx(favorite && "fill-waiting text-waiting")} />
        </button>
      )}
    </div>
  );
}
