import { useQuery } from "@tanstack/react-query";
import { useParams } from "@tanstack/react-router";

import type { HarnessId, FlowNode } from "../api";
import { harnessName, harnessOf, preferredHarness, useHarnesses } from "../harness";
import { libraryQuery, profilesQuery } from "../queries";
import { agentHint, useLibraryAgents } from "./AgentPicker";
import { ModeSelect } from "./ModePicker";
import { ModelPicker } from "./ModelPicker";
import { Field, Select } from "./ui";
import { startsAsChat } from "../modes";

export type StartStep = Extract<FlowNode, { type: "start_session" }>;

/** The agent a step starts: a Start an agent's, or a Decide's (which always starts read-only, without a mode of its own). */
export type AgentChoice = Pick<StartStep, "agent" | "harness" | "profile" | "model"> & { mode?: string | null };

/** What "Agent" may change of a step that starts an agent. */
export type AgentPatch = Partial<Pick<StartStep, "agent" | "harness" | "profile" | "model" | "mode">>;

const SEP = "\u0000";

/**
 * Which agent a step starts, as one choice: a library agent, one of the
 * owner's profiles, or a harness as it is. Model and mode sit folded below
 * it, for the step that needs another than the choice brings.
 */
export function StepAgent({
  id,
  step,
  onChange,
  compact,
  noMode,
}: {
  id: string;
  step: AgentChoice;
  onChange: (patch: AgentPatch) => void;
  /** In a column's card: without the explanation, and with the overrides closed. */
  compact?: boolean;
  /** Its mode is the step's own (a decider's is read-only): only the model is offered. */
  noMode?: boolean;
}) {
  const { projectId } = useParams({ strict: false });
  const agents = useLibraryAgents(projectId);
  const profileList = useQuery(profilesQuery);
  const profiles = profileList.data ?? [];
  const harnessList = useHarnesses(projectId);
  const harnesses = harnessList.data ?? [{ harness: preferredHarness(), installed: true }];
  const library = useQuery(libraryQuery(projectId));
  const key = (kind: string, harness: HarnessId, name = "") => [kind, harness, name].join(SEP);

  const value = step.agent ? key("agent", step.harness, step.agent) : step.profile ? key("profile", step.harness, step.profile) : key("harness", step.harness);
  const agent = agents.find((a) => a.name === step.agent);

  const known =
    (step.agent ? !!agent : step.profile ? profiles.some((p) => p.harness === step.harness && p.name === step.profile) : true) &&
    harnesses.some((h) => h.harness === step.harness);

  // "Missing" only once the lists have loaded: before, the step's own choice
  // isn't among them yet (the example project's demo agent, for one).
  const loaded = profileList.isSuccess && harnessList.isSuccess && library.isSuccess;

  const pick = (picked: string) => {
    const [kind, harness, name] = picked.split(SEP);

    if (picked === value || !harness) return;
    // Another choice starts clean: what was overridden belonged to the last one.
    const clean = { model: undefined, mode: undefined };

    if (kind === "agent") onChange({ ...clean, agent: name, harness: harnessOf(harness), profile: undefined });
    else if (kind === "profile") onChange({ ...clean, agent: undefined, harness: harnessOf(harness), profile: name });
    else onChange({ ...clean, agent: undefined, harness: harnessOf(harness), profile: undefined });
  };

  // What is set says itself in the summary: "Model and mode: haiku · plan".
  const set = [step.model, step.mode, step.agent && step.profile ? `profile ${step.profile}` : undefined].filter(Boolean);
  const overridden = set.length > 0;

  return (
    <>
      <Field label="Agent" htmlFor={id} hint={agentHint(agent) ?? (compact ? undefined : "A library agent, one of the project owner's profiles, or a harness as it is.")}>
        <Select id={id} value={value} onChange={(e) => pick(e.target.value)}>
          {agents.map((a) => (
            <option key={a.id} value={key("agent", a.harness, a.name)}>
              {a.name} · agent · {harnessName(a.harness)}
              {a.access === "read_only" ? " · read only" : ""}
            </option>
          ))}
          {profiles.map((p) => (
            <option key={p.id} value={key("profile", p.harness, p.name)}>
              {p.name} · profile · {harnessName(p.harness)}
            </option>
          ))}
          {harnesses.map((h) => (
            <option key={h.harness} value={key("harness", h.harness)}>
              {harnessName(h.harness)}
              {h.installed ? "" : " (not installed)"}
            </option>
          ))}
          {!known && (
            <option value={value}>
              {step.agent ?? step.profile ?? harnessName(step.harness)}
              {loaded ? " (missing)" : ""}
            </option>
          )}
        </Select>
      </Field>
      <details open={(overridden && !compact) || undefined} className="group rounded-md border border-line px-3 py-2">
        <summary className="cursor-pointer truncate text-[12.5px] text-muted select-none hover:text-fg">
          {noMode ? "Model" : "Model and mode"}
          {overridden ? <span className="text-fg-2">: {set.join(" · ")}</span> : <span className="text-subtle"> (from the agent)</span>}
        </summary>
        <div className="mt-2 flex flex-col gap-3">
          <div className="flex flex-col gap-1.5">
            <label htmlFor={`${id}-model`} className="text-subtle">
              Model
            </label>
            <ModelPicker id={`${id}-model`} harness={step.harness} value={step.model ?? ""} onChange={(m) => onChange({ model: m || undefined })} />
          </div>
          {!noMode && (
            <Field label="Mode" htmlFor={`${id}-mode`} hint="How the agent starts. Empty: what the choice above brings, else the harness's default.">
              <ModeSelect id={`${id}-mode`} harness={step.harness} chat={startsAsChat(step.harness, false)} value={step.mode ?? ""} onChange={(mode) => onChange({ mode: mode || undefined })} />
            </Field>
          )}
          {step.agent && step.profile && (
            <p className="text-[12.5px] text-muted">
              It also starts with the profile “{step.profile}”.{" "}
              <button type="button" className="text-accent hover:underline" onClick={() => onChange({ profile: undefined })}>
                Remove the profile
              </button>
            </p>
          )}
        </div>
      </details>
    </>
  );
}
