import type { FlowNode, Step } from "./api";
import { kindInfo, type ProjectAction } from "./flowKinds";
import { bool, fields, jsonObject, list, num, parseJson, text, texts, type JsonObject, type JsonValue, type Raw } from "./parse";

/**
 * Nodes of a plugin's kinds. The server keeps one as its type,
 * `<plugin>/<kind>`, with its settings beside the node's own fields
 * (`core::workflow::PluginStep`); the generated `Step` knows only Stithy's own
 * kinds, so the editors reach a plugin node's settings through here.
 */
export type PluginKind = `${string}/${string}`;

export const isPluginKind = (kind: string): kind is PluginKind => /^[a-z0-9-]+\/[A-Za-z0-9_-]+$/.test(kind);

export type Settings = JsonObject;

/** The fields every node has, which aren't a plugin's settings. */
const NODE_FIELDS = new Set(["id", "state", "label", "x", "y", "stages", "type"]);

/** A plugin node's settings. */
export function pluginSettings(n: FlowNode | Step): Settings {
  const all = jsonObject(parseJson(JSON.stringify(n))) ?? {};

  return Object.fromEntries(Object.entries(all).filter(([k]) => !NODE_FIELDS.has(k)));
}

/** A step of a plugin's kind with these settings. */
export function pluginStep(kind: PluginKind, settings: Settings): Step {
  const step: Raw = { ...settings, type: kind };

  // SAFETY: what the server keeps for a plugin's node (see above); Step's union lacks the kind.
  return step as Step;
}

/** A plugin's step for an automation, with its settings' defaults. */
export function pluginAction(kind: PluginKind): ProjectAction {
  const step: Raw = { ...schemaDefaults(kind), type: kind };

  // SAFETY: as `pluginStep`; an automation's steps are Step's too.
  return step as ProjectAction;
}

/** The plugin a kind comes from: its name, for "from …". */
export const pluginOf = (kind: string) => (isPluginKind(kind) ? (kindInfo(kind)?.plugin_name ?? kindInfo(kind)?.plugin) : undefined);

/** One field of a plugin kind's settings, read from its JSON Schema. */
export interface SchemaField {
  name: string;
  label: string;
  hint: string;
  /** `text` and `long` take templates (`{{task.title}}`); a `secret` is kept sealed and never shown again. */
  /** A `workflow` is one of the project's workflows by its id (`format: "workflow"`; empty: the default). */
  kind: "text" | "long" | "secret" | "number" | "integer" | "boolean" | "choice" | "workflow";
  choices: string[];
  required: boolean;
  initial: JsonValue;
}

/** "max_count" → "Max count". */
const humane = (name: string) => {
  const words = name.replace(/[_-]+/g, " ").trim();

  return words.charAt(0).toUpperCase() + words.slice(1);
};

/** What kind of field a property is: a choice, a text (long), a number, a switch; none for anything else. */
function fieldKind(spec: Readonly<Record<string, Raw>>, choices: string[]): SchemaField["kind"] | null {
  if (choices.length > 0) return "choice";

  switch (text(spec.type)) {
    case "string":
      if (text(spec.format) === "password" || bool(spec.writeOnly) === true) return "secret";

      if (text(spec.format) === "workflow") return "workflow";

      return text(spec["x-widget"]) === "textarea" || text(spec.format) === "textarea" ? "long" : "text";
    case "number":
      return "number";
    case "integer":
      return "integer";
    case "boolean":
      return "boolean";
    default:
      return null;
  }
}

/** A property's default as a setting, if it is one of its kind. */
function initialOf(kind: SchemaField["kind"], given: Raw, choices: string[]): JsonValue {
  switch (kind) {
    case "boolean":
      return bool(given) ?? false;
    case "number":
    case "integer":
      return num(given) ?? 0;
    case "choice":
      return choices.find((c) => c === given) ?? choices[0] ?? "";
    default:
      return text(given) ?? "";
  }
}

/** The fields a kind's schema describes, in its order: strings, numbers, booleans and choices. */
export function schemaFields(kind: string): SchemaField[] {
  return fieldsOfSchema(kindInfo(kind)?.schema);
}

/** A secret setting the server keeps sealed (`{"$sealed": …}`): it is set, but its text never comes back. */
export const isSealed = (value: JsonValue | undefined) => text(jsonObject(value)?.$sealed) !== undefined;

/** The fields a JSON Schema object describes, in its order (a kind's settings, a channel's). */
export function fieldsOfSchema(given: Raw): SchemaField[] {
  const schema = fields(given);
  const properties = fields(schema?.properties);

  if (!properties) return [];
  const required = texts(schema?.required);

  return Object.entries(properties).flatMap(([name, raw]): SchemaField[] => {
    const spec = fields(raw);

    if (!spec) return [];
    const choices = list(spec.enum) ? texts(spec.enum) : [];
    const kind = fieldKind(spec, choices);

    if (!kind) return [];

    return [
      {
        name,
        label: text(spec.title) ?? humane(name),
        hint: text(spec.description) ?? "",
        kind,
        choices,
        required: required.includes(name),
        initial: initialOf(kind, spec.default, choices),
      },
    ];
  });
}

/** A new node's settings: each field's default. */
export const schemaDefaults = (kind: string): Settings => Object.fromEntries(schemaFields(kind).map((f) => [f.name, f.initial]));

/** A plugin node on the canvas, in a line: its settings' values. */
export function pluginSummary(n: FlowNode | Step): string {
  const settings = pluginSettings(n);

  const shown = schemaFields(n.type).flatMap((f) => {
    const value = text(settings[f.name])?.split("\n")[0]?.trim();

    return value ? [value] : [];
  });

  return shown.join(" · ") || kindInfo(n.type)?.hint || "";
}

/** The node with these settings, its own fields (place, name, stages) kept. */
export function withSettings(n: FlowNode, settings: Settings): FlowNode {
  const node: Raw = { id: n.id, state: n.state, label: n.label, x: n.x, y: n.y, stages: n.stages, ...settings, type: n.type };

  // SAFETY: a plugin's node, as `pluginStep` makes them, with the fields every node has.
  return node as FlowNode;
}
