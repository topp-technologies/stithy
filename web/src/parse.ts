// The app's input boundary: values from outside its types (the URL's search,
// JSON from agents' tool calls, settings files, the browser's storage) are
// parsed here, and only here, into the types the rest of the code works with.
// The lint rules against `typeof` and `unknown` are off in this file only.

/** A value from outside, not yet parsed. */
export type Raw = unknown;

/** An object from outside: its fields, not yet parsed. */
export type RawFields = Readonly<Record<string, Raw>>;

/** A string (a number as its text: the router reads `?q=8` as one), else undefined. */
export function text(value: Raw): string | undefined {
  if (typeof value === "number" && Number.isFinite(value)) return String(value);

  return typeof value === "string" ? value : undefined;
}

/** A finite number, else undefined. */
export function num(value: Raw): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

/** A boolean, else undefined. */
export function bool(value: Raw): boolean | undefined {
  return typeof value === "boolean" ? value : undefined;
}

/** A plain object's fields (not an array), else undefined. */
export function fields(value: Raw): RawFields | undefined {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return undefined;

  // SAFETY: a non-null, non-array object; its fields stay unparsed (`Raw`).
  return value as RawFields;
}

/** An array's items, unparsed, else undefined. */
export function list(value: Raw): readonly Raw[] | undefined {
  return Array.isArray(value) ? value : undefined;
}

/** Only the strings of an array (none when it isn't one). */
export function texts(value: Raw): string[] {
  return (list(value) ?? []).flatMap((v) => (typeof v === "string" ? [v] : []));
}

/** One of `options`, else undefined. */
export function oneOf<T extends string>(value: Raw, options: readonly T[]): T | undefined {
  return options.find((o) => o === value);
}

/** True for a flag in a URL: `true`, "true" or 1. */
export function flag(value: Raw): boolean {
  return value === true || value === "true" || value === 1;
}

/** JSON text parsed, else undefined. */
export function json(source: string): Raw {
  try {
    return JSON.parse(source);
  } catch {
    return undefined;
  }
}

/**
 * `values` without its undefined fields: a URL's search keeps only what is
 * set, so links don't carry `?at=undefined`.
 */
export function defined<T extends object>(values: T): { [K in keyof T]?: Exclude<T[K], undefined> } {
  // SAFETY: only fields whose value is undefined are left out; the others keep their types.
  return Object.fromEntries(Object.entries(values).filter(([, v]) => v !== undefined)) as {
    [K in keyof T]?: Exclude<T[K], undefined>;
  };
}

/** A value JSON can hold. */
export type JsonValue = string | number | boolean | null | JsonValue[] | JsonObject;

/** A JSON object. */
export interface JsonObject {
  [key: string]: JsonValue;
}

/** JSON text parsed as a JSON value (an exception when it isn't JSON). */
export function parseJson(source: string): JsonValue {
  // SAFETY: JSON.parse returns JSON values only, which is what JsonValue describes.
  return JSON.parse(source) as JsonValue;
}

/** A JSON value that is an object (not an array or null), else undefined. */
export function jsonObject(value: JsonValue | undefined): JsonObject | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value) ? value : undefined;
}

/** A plugin view's call from its frame: `{stithy: 1, id, call, ...}`. */
export interface FrameCall {
  id: string | number;
  /** `hello`, `api`… */
  call: string;
  /** The rest of the message, for the call to read. */
  fields: RawFields;
}

/** A message from a plugin's frame, if it is a call. */
export function frameCall(value: Raw): FrameCall | undefined {
  const d = fields(value);
  const call = text(d?.call);
  const id = typeof d?.id === "number" ? d.id : text(d?.id);

  if (!d || d.stithy !== 1 || call === undefined || id === undefined) return undefined;

  return { id, call, fields: d };
}
