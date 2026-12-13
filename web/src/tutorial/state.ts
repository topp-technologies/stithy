import {
  queryOptions,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useRef } from "react";

import { api } from "../api";
import type { Project, TutorialFacts } from "../gen";
import { prefQuery, usePatchPref, usePrefSync, useSetPref, type PrefPatch } from "../queries";

/** The tutorial's progress, kept per user on the server (the `tutorial` preference). */
export interface TutorialState {
  project_id: string;
  /** The current item and its screen. */
  item: string;
  screen: number;
  paused: boolean;
  /** Items ticked off by hand: done, or not wanted. */
  ticked: string[];
  /** Items done that only the browser sees (the terminal opened, the search used…). */
  seen: string[];
  /** Phones: steps you act on show as one line (the user folded the card). */
  folded?: boolean;
}

const PREF = "tutorial";

export const tutorialFactsQuery = (projectId: string) =>
  queryOptions({
    queryKey: ["tutorial", projectId],
    queryFn: () => api<TutorialFacts>(`/projects/${projectId}/tutorial`),
  });

/** Items `next` has that `base` hasn't. */
const without = (next: string[], base: string[]) => next.filter((x) => !base.includes(x));

/** What `next` changed of `base`: fields set, and list items added or taken away. */
export function tutorialPatch(base: TutorialState, next: TutorialState): PrefPatch<TutorialState> {
  const set: Partial<TutorialState> = {};

  if (next.project_id !== base.project_id) set.project_id = next.project_id;

  if (next.item !== base.item) set.item = next.item;

  if (next.screen !== base.screen) set.screen = next.screen;

  if (next.paused !== base.paused) set.paused = next.paused;

  if (next.folded !== base.folded) set.folded = next.folded ?? false;

  const lists = (from: TutorialState, to: TutorialState) => {
    const changed: Partial<TutorialState> = {};
    const ticked = without(to.ticked, from.ticked);
    const seen = without(to.seen, from.seen);

    if (ticked.length) changed.ticked = ticked;

    if (seen.length) changed.seen = seen;

    return changed;
  };

  return { set, add: lists(base, next), remove: lists(next, base) };
}

export function useTutorialState() {
  // Another tab's progress shows here too, and on coming back to this one;
  // another device's within half a minute.
  const pref = useQuery({ ...prefQuery<TutorialState>(PREF), refetchOnWindowFocus: "always", refetchInterval: 30_000 });
  const set = useSetPref<TutorialState | null>(PREF);
  const merge = usePatchPref<TutorialState>(PREF);

  usePrefSync(PREF);
  const state = pref.data ?? null;
  // Two updates in one go (fold, then move on) build on each other, not both on what was rendered.
  const latest = useRef(state);
  useEffect(() => {
    latest.current = state;
  }, [state]);

  const facts = useQuery({
    ...tutorialFactsQuery(state?.project_id ?? ""),
    enabled: !!state,
    retry: false,
  });

  return {
    state,
    /** Not read yet: no state doesn't mean none started. */
    loading: pref.isPending,
    facts: facts.data,
    /** The example project is gone (deleted elsewhere). */
    lost: facts.isError,
    save: (next: TutorialState | null) => {
      latest.current = next;
      set.mutate(next);
    },
    update: (
      patch:
        Partial<TutorialState> | ((s: TutorialState) => Partial<TutorialState>),
    ) => {
      const base = latest.current;

      if (!base) return;

      const next = {
        ...base,
        ...(patch instanceof Function ? patch(base) : patch),
      };

      latest.current = next;
      // Only what changed, merged on the server: another tab's progress stays.
      merge.mutate({ patch: tutorialPatch(base, next), shown: next });
    },
  };
}

/** Creates the example project and starts at the first item. */
export function useStartTutorial() {
  const qc = useQueryClient();
  const set = useSetPref<TutorialState | null>(PREF);

  return useMutation({
    mutationFn: () => api<Project>("/tutorial", { method: "POST" }),
    onSuccess: (project, _vars) => {
      void qc.invalidateQueries({ queryKey: ["projects"] });
      set.mutate({
        project_id: project.id,
        item: "board",
        screen: 0,
        paused: false,
        ticked: [],
        seen: [],
      });
    },
  });
}

/** Deletes the example project, its agents and its folder, and ends the tutorial. */
export function useDeleteExample() {
  const qc = useQueryClient();
  const set = useSetPref<TutorialState | null>(PREF);

  return useMutation({
    mutationFn: (projectId: string) =>
      api(`/projects/${projectId}/tutorial`, { method: "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["projects"] });
      set.mutate(null);
    },
  });
}
