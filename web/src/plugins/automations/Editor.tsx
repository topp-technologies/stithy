import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowLeft, Pause, Play, Settings2, Trash2, X } from "lucide-react";

import { api, type Flow } from "../../api";
import { text } from "../../parse";
import { frame } from "../frame";
import { Bar } from "./Bar";
import { goAt } from "./nav";
import { automationsQuery, fieldsQuery, proposalQuery, runsQuery, useSave } from "./queries";
import type { Automation, AutomationOptions, AutomationProposal, AutomationSaved, OptionField } from "./types";
import { usePeople } from "../../components/Assignee";
import { sessionQuery } from "../../auth";
import { flowProblems, flowStartsAgent, sameEdge, tidy, unreached as unreachedOf } from "./flow";
import { LayoutTools, UndoRedo, useArrange, type Remember } from "../../components/flow/FlowTools";
import { changedNode, useHistory, useUndoKeys, type Stacks } from "../../history";
import { AutomationCanvas, type FlowSelection } from "./Canvas";
import { AutomationInspector } from "./Inspector";
import { ask } from "../../components/Confirm";
import { Dialog } from "../../components/Dialog";
import { Button, ErrorText, Field, Input, Select } from "../../components/ui";
import { useHarnesses } from "../../harness";
import { Text } from "./Text";
import { RunNow } from "./RunNow";
import { RunItem, WebhookInfo, useWaitingAgents } from "./Automations";

// The frame has no storage of its own: Stithy's page keeps it for the plugin.
const inFrame: Remember = { get: (key) => frame().kept(key), set: (key, value) => void frame().keep(key, value) };

// An automation's editor: its flow on a canvas (a list on a phone), the
// selected node's settings beside it, and Save below once it changed.

/** What a flow's steps do as a person (crates/stithyd/src/services/steps.rs says the same). */
function scopesOf(flow: Flow): string[] {
  const scopes = new Set<string>(["tasks.read"]);

  for (const n of flow.nodes) {
    if (n.type === "create_task") scopes.add("tasks.write");
    else if (n.type === "start_session" || n.type === "ask_assistant") scopes.add("agents.start");
    else if (n.type === "run_command") scopes.add("code.write");
  }

  return [...scopes];
}

/** A new automation starts empty: what starts it is the first thing to say (an agent, the step that costs, isn't assumed). */
const newFlow = (): Flow => ({ nodes: [], edges: [] });

/** The editor of a new automation ("new") or a saved one (its id); "?proposal" after it: opened with what the assistant proposed. */
export function AutomationEditorPage({ projectId, at }: { projectId: string; at: string }) {
  const [which, query] = at.split("?");
  const automationId = which === "new" ? undefined : which;
  const fromProposal = query === "proposal";
  const list = useQuery(automationsQuery(projectId));
  const saved = automationId ? list.data?.find((a) => a.id === automationId) : undefined;
  const asked = useQuery({ ...proposalQuery(projectId), enabled: fromProposal });
  // What the assistant proposed, if it was opened from its card (and is for this automation).
  const proposal = fromProposal ? asked.data : undefined;
  const forThis = proposal && (proposal.automation_id ?? undefined) === automationId ? proposal : undefined;

  if (fromProposal && asked.isPending) return null;

  if (automationId && !saved)
    return (
      <div className="p-5">
        <ErrorText error={list.error} />
        {list.data && <p className="text-subtle">This automation is gone.</p>}
      </div>
    );

  return <Editor key={`${saved?.id ?? "new"}:${forThis?.created_at ?? ""}`} projectId={projectId} saved={saved} proposal={forThis} />;
}

interface Draft {
  name: string;
  flow: Flow;
  options: AutomationOptions;
}

const draftOf = (saved: Automation | undefined): Draft => (saved ? { name: saved.name, flow: saved.flow, options: saved.options ?? {} } : { name: "", flow: newFlow(), options: {} });

/** What was done in the editor of a new automation, going on in the editor of the one it created. */
const handedOn = new Map<string, Stacks<Draft>>();

/** A draft to compare: arranged automatically, where the nodes are isn't a change. */
const comparable = (d: Draft, auto: boolean) => JSON.stringify(auto ? { ...d, flow: { ...d.flow, nodes: d.flow.nodes.map((n) => ({ ...n, x: 0, y: 0 })) } } : d);

function Editor({ projectId, saved, proposal }: { projectId: string; saved?: Automation; proposal?: AutomationProposal }) {
  const qc = useQueryClient();
  const harnesses = useHarnesses(projectId);
  const harness = harnesses.first;
  // A new one starts once; a saved one from what was saved, again after each save.
  const version = saved ? `${saved.id}:${saved.updated_at}` : "new";
  const [base, setBase] = useState(() => ({ version, draft: draftOf(saved) }));
  // Opened from the assistant's proposal: its flow, unsaved, on what is saved.
  const [carried] = useState(() => (saved ? handedOn.get(saved.id) : undefined));
  // Handed on from Create: its undo goes on, from what the server saved.
  const history = useHistory<Draft>(() => (proposal ? { name: proposal.name, flow: proposal.flow, options: base.draft.options } : base.draft), carried && { ...carried, present: base.draft });

  useEffect(() => {
    if (saved) handedOn.delete(saved.id);
  }, [saved?.id]);
  const { value: draft, set: setDraft } = history;
  const [proposed, setProposed] = useState(!!proposal);
  const [auto, setAuto] = useArrange("auto", inFrame);

  if (base.version !== version) {
    const next = draftOf(saved);
    setBase({ version, draft: next });

    // Saved from here, what's shown stays (and can still be undone); saved elsewhere, it's loaded.
    // Only paused or resumed, the saved flow is the same: what's being edited stays.
    if (comparable(next, auto) !== comparable(draft, auto) && comparable(next, auto) !== comparable(base.draft, auto)) history.reset(next);
  }

  const initial = base.draft;
  // A new one opens its step's settings beside the canvas; on a phone they would take half of it.
  const [selection, setSelection] = useState<FlowSelection>(saved || window.innerWidth < 640 ? null : { kind: "node", id: "step1" });

  // A phone's canvas: one node a row, laid out by itself, with the settings below it.
  const narrow = useSyncExternalStore(
    (on) => {
      const q = window.matchMedia("(max-width: 639px)");
      q.addEventListener("change", on);

      return () => q.removeEventListener("change", on);
    },
    () => window.matchMedia("(max-width: 639px)").matches,
  );

  // A new one's webhook address, shown once, comes along from the page it was made on.
  const [token, setToken] = useState<string | null>(() => (saved && qc.getQueryData<string>(["automation-token", saved.id])) || null);

  useEffect(() => {
    if (saved) qc.removeQueries({ queryKey: ["automation-token", saved.id] });
  }, [qc, saved?.id]);

  const [options, setOptions] = useState(false);
  const fields = useQuery(fieldsQuery(projectId)).data ?? [];
  const [confirmDelete, setConfirmDelete] = useState(false);
  const save = useSave(projectId);
  // Pausing changes only that, of the saved version: what's being edited stays as it is.
  const pause = useSave(projectId);
  const readOnly = saved ? !saved.can_change : false;
  const flow = draft.flow;
  const setFlow = (f: Flow) => history.update((d) => ({ ...d, flow: f }));
  const unreached = useMemo(() => unreachedOf(flow), [flow]);
  const problems = [...(draft.name.trim() ? [] : ["Give it a name."]), ...flowProblems(flow)];
  const dirty = !saved || comparable(initial, auto) !== comparable(draft, auto);

  // Undo and redo select what they brought back or changed, so it shows.
  const step = (back: boolean) => {
    const to = back ? history.stacks.past.at(-1) : history.stacks.future[0];
    const id = to ? changedNode(draft.flow, to.flow) : undefined;

    if (back) history.undo();
    else history.redo();

    if (id) setSelection({ kind: "node", id });
  };

  const undoRedo = { undo: () => step(true), redo: () => step(false) };
  useUndoKeys(undoRedo, !readOnly);

  // What undo took away isn't selected any more.
  const shownSelection =
    selection && (selection.kind === "node" ? flow.nodes.some((n) => n.id === selection.id) : flow.edges.some((e) => sameEdge(e, selection.edge))) ? selection : null;

  const examples = saved?.examples ?? {};
  // The project's automations by name, for a trigger "After another automation".
  const all = useQuery(automationsQuery(projectId)).data;
  const names = useMemo(() => new Map((all ?? []).map((a): [string, string] => [a.id, a.name])), [all]);
  const me = useQuery(sessionQuery).data?.user.id;
  // Its agents run as the one an option says (another plugin's "Runs as"), else as its author.
  const runAs = text(draft.options.run_as) || null;
  const runner = runAs ?? saved?.created_by ?? me;
  const whom = runner === me ? "as you" : runAs ? "as the person it runs as" : "as its author";

  // Leaving with changes asks first; not after Create or Delete, which go on purpose.
  const leaving = useRef(false);
  const changed = !readOnly && dirty && (!!saved || draft.name.trim() !== "" || JSON.stringify(flow) !== JSON.stringify(initial.flow));

  const toList = () => {
    if (leaving.current || !changed) return goAt(null);

    void ask({ title: "Leave without saving your changes to the automation?", confirm: "Leave", danger: true }).then((yes) => yes && goAt(null));
  };

  const submit = async () => {
    // What only an agent's run has goes with the agent.
    const kept = flowStartsAgent(flow) ? draft.options : { ...draft.options, ask_first: undefined };

    // Runs that start by themselves run as its author: Stithy asks them to let Automations act as them, for what its steps do (once).
    if (!readOnly) await frame().delegate(scopesOf(flow)).catch(() => null);

    // Arranged automatically, it's saved as it's shown.
    save.mutate(
      { id: saved?.id, body: { name: draft.name, enabled: saved?.enabled ?? true, flow: auto ? tidy(flow) : flow, options: kept } },
      {
        onSuccess: async (s: AutomationSaved) => {
          setSavedNote(true);

          if (s.token && saved) setToken(s.token);
          else if (s.token) qc.setQueryData(["automation-token", s.automation.id], s.token);

          // The assistant hears that it was saved, and how; before going on, so leaving at once doesn't lose it.
          if (proposed) {
            setProposed(false);
            await api(`/projects/${projectId}/automations/proposal/saved`, { method: "POST", body: { automation_id: s.automation.id } }).catch(() => null);
            void qc.invalidateQueries({ queryKey: proposalQuery(projectId).queryKey });
          }

          if (!saved || proposal) {
            // Undo goes on in the saved one's editor.
            handedOn.set(s.automation.id, history.stacks);
            goAt(s.automation.id);
          }
        },
      },
    );
  };

  // The run Run now started here, shown until closed; "Saved" for a moment after saving.
  const [started, setStarted] = useState<string | null>(null);
  const [savedNote, setSavedNote] = useState(false);
  useEffect(() => {
    if (!savedNote) return;
    const t = setTimeout(() => setSavedNote(false), 2500);

    return () => clearTimeout(t);
  }, [savedNote]);

  const remove = useMutation({
    mutationFn: () => api(`/automations/${saved?.id ?? ""}`, { method: "DELETE" }),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["automations", projectId] });
      leaving.current = true;
      toList();
    },
  });


  return (
    <div className="flex h-full min-h-0 flex-col">
      <Bar leading={<Back onClick={toList} />} title={saved ? saved.name : "New automation"}>
        {!readOnly && <UndoRedo canUndo={history.canUndo} canRedo={history.canRedo} onUndo={undoRedo.undo} onRedo={undoRedo.redo} />}
        {!narrow && !readOnly && (
          <LayoutTools
            auto={auto}
            hint="The nodes stand in columns, in the order a run reaches them."
            onAuto={(on) => {
              setAuto(on);

              // Placing by hand starts from what was shown, unless nothing changed: then from where they were saved.
              if (!on && dirty) history.replace({ ...draft, flow: tidy(flow) });
            }}
            onTidy={() => setFlow(tidy(flow))}
          />
        )}
        {fields.length > 0 && (
          <Button variant="ghost" onClick={() => setOptions(true)} title={fields.map((f) => f.label).join(", ")}>
            <Settings2 size={15} aria-hidden="true" /> <span className="max-sm:sr-only">Options</span>
          </Button>
        )}
        {saved?.can_change && <RunNow automation={saved} icon disabled={dirty} title={dirty ? "Save it first" : undefined} onStarted={(r) => setStarted(r.id)} />}
        {saved?.can_change && (
          <Button variant="ghost" className="text-danger max-sm:px-2" onClick={() => setConfirmDelete(true)} aria-label="Delete" title="Delete">
            <Trash2 size={15} aria-hidden="true" /> <span className="max-sm:sr-only">Delete</span>
          </Button>
        )}
      </Bar>
      <div className="flex items-center gap-2 border-b border-line px-4 py-2 sm:px-5">
        <label htmlFor="automation-name" className="text-[12.5px] text-subtle">
          Name
        </label>
        <Input
          id="automation-name"
          value={draft.name}
          disabled={readOnly}
          onChange={(e) => setDraft({ ...draft, name: e.target.value })}
          placeholder="e.g. Triage when CI is red"
          className="max-w-md flex-1"
        />
        {saved && !saved.enabled && <span className="rounded-full bg-surface-2 px-2 text-[11px] text-subtle">Paused</span>}
        {saved?.can_change && (
          <Button
            variant="ghost"
            disabled={pause.isPending}
            title={saved.enabled ? "Its triggers stop starting it; Run now still works" : "Its triggers start it again"}
            onClick={() => pause.mutate({ id: saved.id, body: { name: saved.name, enabled: !saved.enabled, flow: saved.flow, options: saved.options ?? undefined } })}
          >
            {saved.enabled ? <Pause size={15} aria-hidden="true" /> : <Play size={15} aria-hidden="true" />} {saved.enabled ? "Pause" : "Resume"}
          </Button>
        )}
      </div>
      {readOnly && <p className="border-b border-line px-4 py-2 text-[12.5px] text-subtle sm:px-5">Only its creator, the project's owners and admins change it.</p>}
      {proposed && proposal && (
        <div role="note" aria-label="The assistant's proposal" className="border-b border-line bg-[#2a1d12] px-4 py-2 text-[12.5px] text-fg-2 sm:px-5">
          <p className="font-medium text-fg">The assistant's proposal, not saved yet: change what you like, then save it.</p>
          {proposal.summary && (
            <div className="max-h-24 overflow-y-auto">
              <Text>{proposal.summary}</Text>
            </div>
          )}
        </div>
      )}
      <ErrorText error={remove.error} />
      {savedNote && !dirty && (
        <p role="status" className="border-b border-line px-4 py-2 text-[12.5px] text-done sm:px-5">
          Saved.
        </p>
      )}
      {started && saved && <StartedRun projectId={projectId} automation={saved} runId={started} onClose={() => setStarted(null)} />}

      {/* On a phone the settings sit below the canvas, above the save bar, so neither covers the other. */}
      <div className="relative flex min-h-0 flex-1 max-sm:flex-col">
        <div className="relative min-h-0 min-w-0 flex-1">
          <AutomationCanvas flow={flow} onChange={setFlow} selection={shownSelection} onSelect={setSelection} unreached={unreached} harness={harness} readOnly={readOnly} auto={auto} stacked={narrow} names={names} />
        </div>
        {shownSelection && (
          <aside
            aria-label="Settings"
            className="flex min-h-0 flex-col border-line bg-panel max-sm:max-h-[58%] max-sm:shrink-0 max-sm:rounded-t-2xl max-sm:border-t max-sm:shadow-2xl sm:w-[360px] sm:border-l"
          >
            <AutomationInspector
              projectId={projectId}
              automationId={saved?.id}
              flow={flow}
              onChange={setFlow}
              selection={shownSelection}
              onSelect={setSelection}
              examples={examples}
              harness={harness}
              readOnly={readOnly}
              runsAs={saved?.runs_as ?? null}
              whom={whom}
              onToken={(s) => s.token && setToken(s.token)}
            />
          </aside>
        )}
      </div>

      {!readOnly && (dirty || save.error) && (
        <div className="z-10 border-t border-line bg-panel/95 backdrop-blur">
          <div className="flex flex-col gap-2 px-4 py-3 sm:px-5">
            <ErrorText error={save.error} />
            {problems.length > 0 && (
              <ul aria-label="Problems" className="flex max-h-28 flex-col gap-1 overflow-auto text-[12.5px] text-waiting">
                {problems.map((p) => (
                  <li key={p} className="flex items-start gap-1.5">
                    <AlertTriangle size={13} className="mt-0.5 shrink-0" aria-hidden="true" /> {p}
                  </li>
                ))}
              </ul>
            )}
            <div className="flex flex-wrap items-center gap-2">
              <p data-unsaved className="mr-auto text-[12.5px] text-muted">
                {saved ? "Unsaved changes" : "Not saved yet"}
                {saved?.can_change && <span className="text-subtle"> · Run now runs what's saved</span>}
              </p>
              <Button
                onClick={() => {
                  save.reset();

                  // Undo brings the changes back.
                  if (saved) setDraft(initial);
                  else toList();
                }}
              >
                {saved ? "Discard" : "Cancel"}
              </Button>
              <Button variant="primary" disabled={problems.length > 0 || save.isPending} onClick={() => void submit()}>
                {saved ? "Save" : "Create"}
              </Button>
            </div>
          </div>
        </div>
      )}

      <Dialog open={options} onClose={() => setOptions(false)} title="Options">
        <div className="flex flex-col gap-3">
          <OptionFields projectId={projectId} fields={fields} options={draft.options} readOnly={readOnly} onChange={(o) => setDraft({ ...draft, options: o })} />
          <Button className="self-end" onClick={() => setOptions(false)}>
            Done
          </Button>
        </div>
      </Dialog>
      <Dialog open={token !== null} onClose={() => setToken(null)} title={`Webhook of ${draft.name}`}>
        {token && <WebhookInfo token={token} />}
      </Dialog>
      <Dialog open={confirmDelete} onClose={() => setConfirmDelete(false)} title={`Delete ${saved?.name ?? ""}?`}>
        <div className="flex flex-col gap-3 text-[13px]">
          <p>It and its runs go. What its runs made (tasks, agents) stays.</p>
          <div className="flex justify-end gap-2">
            <Button onClick={() => setConfirmDelete(false)}>Keep it</Button>
            <Button variant="danger" disabled={remove.isPending} onClick={() => remove.mutate()}>
              Delete
            </Button>
          </div>
        </div>
      </Dialog>
    </div>
  );
}

/** The run Run now started from the editor: how it goes, live, without leaving. */
function StartedRun({ projectId, automation, runId, onClose }: { projectId: string; automation: Automation; runId: string; onClose: () => void }) {
  const runs = useQuery(runsQuery(projectId, automation.id));
  const waitingAgents = useWaitingAgents();
  const run = runs.data?.find((r) => r.id === runId);

  return (
    <section aria-label="This run" className="flex items-start gap-2 border-b border-line px-4 py-2 sm:px-5">
      <div className="max-h-[40dvh] min-w-0 flex-1 overflow-y-auto">
        {run ? <RunItem projectId={projectId} automation={automation} run={run} waitingAgents={waitingAgents} /> : <p className="text-[12.5px] text-fg-2">Started…</p>}
      </div>
      <button type="button" onClick={onClose} aria-label="Close the run" className="rounded-md p-1 text-subtle hover:bg-surface-2 hover:text-fg">
        <X size={14} aria-hidden="true" />
      </button>
    </section>
  );
}

/** The options other plugins add (their `fields` hook), each under its key. */
function OptionFields({
  projectId,
  fields,
  options,
  readOnly,
  onChange,
}: {
  projectId: string;
  fields: OptionField[];
  options: AutomationOptions;
  readOnly: boolean;
  onChange: (o: AutomationOptions) => void;
}) {
  const people = usePeople(projectId);
  const me = useQuery(sessionQuery).data?.user;

  return (
    <fieldset disabled={readOnly} className="flex flex-col gap-3">
      <legend className="sr-only">Options</legend>
      {fields.map((f) => {
        const id = `automation-option-${f.key}`;
        const value = options[f.key];
        const set = (v: string | number | boolean | undefined) => onChange({ ...options, [f.key]: v });

        if (f.type === "bool")
          return (
            <label key={f.key} className="flex items-start gap-2 text-fg-2">
              <input type="checkbox" checked={value === true} onChange={(e) => set(e.target.checked)} className="mt-0.5 size-4 accent-[var(--color-accent)]" />
              <span>
                {f.label}
                {f.hint && <span className="block text-[12px] text-subtle">{f.hint}</span>}
              </span>
            </label>
          );

        const choices = f.choices ?? (f.type === "person" ? (people ?? (me ? [me] : [])).map((p) => ({ value: p.id, label: p.display_name ?? p.username })) : null);
        const shown = value == null ? "" : String(value);

        return (
          <Field key={f.key} label={f.label} htmlFor={id} hint={f.hint}>
            {choices ? (
              <Select id={id} value={shown} onChange={(e) => set(e.target.value || undefined)}>
                <option value="">{f.type === "person" ? "Its author" : "None"}</option>
                {choices.map((c) => (
                  <option key={c.value} value={c.value}>
                    {c.label}
                  </option>
                ))}
                {shown && !choices.some((c) => c.value === shown) && <option value={shown}>As set before</option>}
              </Select>
            ) : (
              <Input
                id={id}
                type={f.type === "number" ? "number" : "text"}
                value={shown}
                onChange={(e) => set(e.target.value === "" ? undefined : f.type === "number" ? Number(e.target.value) : e.target.value)}
              />
            )}
          </Field>
        );
      })}
    </fieldset>
  );
}

/** Up to the list (the app's BackButton follows the app's history, which a frame hasn't). */
function Back({ onClick }: { onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label="Back"
      title="Up to the automations"
      className="flex size-9 shrink-0 items-center justify-center rounded-lg text-muted hover:bg-surface-2 hover:text-fg"
    >
      <ArrowLeft size={18} aria-hidden="true" />
    </button>
  );
}
