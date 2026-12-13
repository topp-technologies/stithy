// Schedules as people pick them (every N minutes, daily at, …) and as the
// server takes them: a 5-field cron. Anything else is "custom".

export type ScheduleKind = "minutes" | "hours" | "daily" | "weekdays" | "weekly" | "custom";

export interface SchedulePreset {
  kind: ScheduleKind;
  /** Every N minutes or hours. */
  every: number;
  /** "HH:MM" for daily, weekdays and weekly. */
  at: string;
  /** 0 = Sunday … 6 = Saturday, for weekly. */
  weekday: number;
  /** The cron, for custom. */
  cron: string;
}

export const scheduleKinds: { kind: ScheduleKind; label: string }[] = [
  { kind: "minutes", label: "Every few minutes" },
  { kind: "hours", label: "Every few hours" },
  { kind: "daily", label: "Daily" },
  { kind: "weekdays", label: "Weekdays" },
  { kind: "weekly", label: "Weekly" },
  { kind: "custom", label: "Custom (cron)" },
];

/** The steps that divide an hour or a day evenly: others leave a short gap at the turn. */
export const everyMinutes = [1, 2, 3, 4, 5, 6, 10, 12, 15, 20, 30];
export const everyHours = [1, 2, 3, 4, 6, 8, 12];

export const weekdayNames = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

const DEFAULTS: SchedulePreset = { kind: "weekdays", every: 15, at: "09:00", weekday: 1, cron: "0 9 * * 1-5" };

const int = (s: string | undefined) => (s != null && /^\d+$/.test(s) ? Number(s) : null);

const pad = (n: number) => String(n).padStart(2, "0");

/** The preset a cron is, else custom. */
export function presetOf(cron: string): SchedulePreset {
  const fields = cron.trim().split(/\s+/);
  const base: SchedulePreset = { ...DEFAULTS, kind: "custom", cron: cron.trim() };

  if (fields.length !== 5) return base;

  const [min, hour, day, month, weekday] = fields;

  if (day !== "*" || month !== "*") return base;

  const step = (s: string | undefined) => (s === "*" ? 1 : s?.startsWith("*/") ? int(s.slice(2)) : null);
  const everyMin = step(min);

  if (everyMin != null && hour === "*" && weekday === "*") return { ...base, kind: "minutes", every: everyMin };

  const everyHour = step(hour);

  if (min === "0" && everyHour != null && weekday === "*") return { ...base, kind: "hours", every: everyHour };

  const m = int(min);
  const h = int(hour);

  if (m == null || h == null || m > 59 || h > 23) return base;

  const at = `${pad(h)}:${pad(m)}`;

  if (weekday === "*") return { ...base, kind: "daily", at };

  if (weekday === "1-5") return { ...base, kind: "weekdays", at };

  const w = int(weekday);

  if (w != null && w <= 7) return { ...base, kind: "weekly", at, weekday: w % 7 };

  return base;
}

/** The cron a preset writes. */
export function cronOf(p: SchedulePreset): string {
  const [h, m] = p.at.split(":").map((x) => Number(x) || 0);
  const time = `${m ?? 0} ${h ?? 0}`;

  switch (p.kind) {
    case "minutes":
      return `*/${Math.max(1, p.every)} * * * *`;
    case "hours":
      return `0 */${Math.max(1, p.every)} * * *`;
    case "daily":
      return `${time} * * *`;
    case "weekdays":
      return `${time} * * 1-5`;
    case "weekly":
      return `${time} * * ${p.weekday}`;
    case "custom":
      return p.cron;
  }
}

/** A cron in words, for captions; the server's preview says it best. */
export function scheduleLabel(cron: string): string {
  const p = presetOf(cron);

  switch (p.kind) {
    case "minutes":
      return p.every === 1 ? "Every minute" : `Every ${p.every} minutes`;
    case "hours":
      return p.every === 1 ? "Every hour" : `Every ${p.every} hours`;
    case "daily":
      return `Daily at ${p.at}`;
    case "weekdays":
      return `Weekdays at ${p.at}`;
    case "weekly":
      return `${weekdayNames[p.weekday]}s at ${p.at}`;
    case "custom": {
      // Monthly on a day, a common one the presets don't offer.
      const [m, h, day, month, weekday] = cron.trim().split(/\s+/);
      const [mi, hi, di] = [int(m), int(h), int(day)];

      if (mi != null && hi != null && di != null && month === "*" && weekday === "*") return `Monthly on day ${di} at ${pad(hi)}:${pad(mi)}`;

      return cron.trim() ? `Cron “${cron.trim()}”` : "No schedule yet";
    }
  }
}

/** "2 h", "90 min", "3 days". */
export function waitSpan(minutes: number): string {
  if (minutes >= 1440 && minutes % 1440 === 0) return minutes === 1440 ? "1 day" : `${minutes / 1440} days`;

  if (minutes >= 60 && minutes % 60 === 0) return `${minutes / 60} h`;

  return `${minutes} min`;
}
