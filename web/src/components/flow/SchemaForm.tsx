import { useQuery } from "@tanstack/react-query";

import type { FlowNode } from "../../api";
import { boardQuery } from "../../queries";
import { kindInfo } from "../../flowKinds";
import { num, text, type JsonValue } from "../../parse";
import { isSealed, pluginOf, pluginSettings, schemaFields, withSettings, type SchemaField, type Settings } from "../../plugins";
import { Button, Field, Input, Select, Textarea } from "../ui";

/**
 * A plugin's settings, as a form drawn from a JSON Schema's fields: texts
 * (for a node, templates: `{{task.title}}`), numbers, switches and choices.
 */
export function SchemaForm({
  fields,
  settings,
  onChange,
  templates = true,
  idPrefix = "plugin",
  projectId,
}: {
  fields: SchemaField[];
  settings: Settings;
  onChange: (settings: Settings) => void;
  /** Its texts are templates (a node's), with a hint saying so. */
  templates?: boolean;
  idPrefix?: string;
  /** The project a node is in: its workflows for a `workflow` field. */
  projectId?: string;
}) {
  const asksWorkflow = fields.some((f) => f.kind === "workflow");
  const workflows = useQuery({ ...boardQuery(projectId ?? ""), enabled: !!projectId && asksWorkflow }).data?.workflows ?? [];
  const set = (name: string, value: JsonValue) => onChange({ ...settings, [name]: value });

  if (fields.length === 0) return <p className="text-[12.5px] text-subtle">It has no settings.</p>;

  return (
    <div className="flex flex-col gap-3" aria-label="Its settings" role="group">
      {fields.map((f) => {
        const id = `${idPrefix}-${f.name}`;
        const value = settings[f.name] ?? f.initial;
        const label = f.required ? `${f.label} *` : f.label;

        if (f.kind === "boolean") {
          return (
            <label key={f.name} className="flex items-start gap-2.5 text-fg-2">
              <input type="checkbox" checked={value === true} onChange={(e) => set(f.name, e.target.checked)} className="mt-0.5 size-4 shrink-0 accent-[var(--color-accent)]" />
              <span>
                {f.label}
                {f.hint && <span className="block text-[12px] text-subtle">{f.hint}</span>}
              </span>
            </label>
          );
        }

        if (f.kind === "choice") {
          return (
            <Field key={f.name} label={label} htmlFor={id} hint={f.hint || undefined}>
              <Select id={id} value={text(value) ?? ""} onChange={(e) => set(f.name, e.target.value)}>
                {f.choices.map((c) => (
                  <option key={c} value={c}>
                    {c}
                  </option>
                ))}
              </Select>
            </Field>
          );
        }

        if (f.kind === "workflow") {
          return (
            <Field key={f.name} label={label} htmlFor={id} hint={f.hint || undefined}>
              <Select id={id} value={text(value) ?? ""} onChange={(e) => set(f.name, e.target.value)}>
                <option value="">The default workflow</option>
                {workflows.map((w) => (
                  <option key={w.id} value={w.id}>
                    {w.workflow.name}
                  </option>
                ))}
              </Select>
            </Field>
          );
        }

        if (f.kind === "secret") {
          return (
            <Field key={f.name} label={label} htmlFor={id} hint={[f.hint, "Kept sealed: it isn't shown again."].filter(Boolean).join(" ")}>
              {isSealed(value) ? (
                <div className="flex items-center gap-2">
                  <span id={id} className="flex-1 font-mono text-[13px] text-muted">
                    •••• set
                  </span>
                  <Button onClick={() => set(f.name, "")}>Replace</Button>
                </div>
              ) : (
                <Input id={id} type="password" autoComplete="off" value={text(value) ?? ""} required={f.required} onChange={(e) => set(f.name, e.target.value)} />
              )}
            </Field>
          );
        }

        if (f.kind === "number" || f.kind === "integer") {
          return (
            <Field key={f.name} label={label} htmlFor={id} hint={f.hint || undefined}>
              <Input
                id={id}
                type="number"
                step={f.kind === "integer" ? 1 : "any"}
                value={num(value) ?? ""}
                onChange={(e) => set(f.name, e.target.value === "" ? null : Number(e.target.value))}
              />
            </Field>
          );
        }

        const shown = text(value) ?? "";
        const hint = [f.hint, templates ? "A template: {{task.title}}, {{doc.summary}}, {{input}} …" : ""].filter(Boolean).join(" ");

        return (
          <Field key={f.name} label={label} htmlFor={id} hint={hint}>
            {f.kind === "long" ? (
              <Textarea id={id} rows={3} value={shown} required={f.required} onChange={(e) => set(f.name, e.target.value)} />
            ) : (
              <Input id={id} value={shown} required={f.required} onChange={(e) => set(f.name, e.target.value)} />
            )}
          </Field>
        );
      })}
    </div>
  );
}

/** A plugin's node in an inspector: where it comes from, and its settings. */
export function PluginNodeFields({ node, onChange, projectId }: { node: FlowNode; onChange: (node: FlowNode) => void; projectId?: string }) {
  const from = pluginOf(node.type);
  const gate = kindInfo(node.type)?.group === "gate";

  return (
    <>
      {from ? (
        <p className="text-[12px] text-subtle">
          From the plugin <span className="text-fg-2">{from}</span>
          {gate ? ": asked before a task enters this state." : ". What it answers is {{output}} for the steps after it."}
        </p>
      ) : (
        <p className="text-[12px] text-waiting">Its plugin isn&apos;t running here (Marketplace → Installed): it fails until it runs again.</p>
      )}
      <SchemaForm fields={schemaFields(node.type)} settings={pluginSettings(node)} onChange={(settings) => onChange(withSettings(node, settings))} projectId={projectId} />
    </>
  );
}
