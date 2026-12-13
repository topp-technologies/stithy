import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { api, type SchedulePreview } from "../api";
import { oneOf } from "../parse";
import { cronOf, everyHours, everyMinutes, presetOf, scheduleKinds, weekdayNames, type SchedulePreset } from "../schedule";
import { Field, Input, Select } from "./ui";

/** A schedule's next times in the server's time zone, as people read them. */
function when(iso: string, zone: string) {
  const options: Intl.DateTimeFormatOptions = { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit", hourCycle: "h23" };

  try {
    return new Date(iso).toLocaleString(undefined, { ...options, timeZone: zone });
  } catch {
    // A zone the browser doesn't know (an offset): the browser's own.
    return new Date(iso).toLocaleString(undefined, options);
  }
}

const kinds = scheduleKinds.map((k) => k.kind);

/** The server's reading of a cron: in words, its next times, or what's wrong. */
export function useSchedulePreview(cron: string) {
  const [settled, setSettled] = useState(cron);

  useEffect(() => {
    const t = setTimeout(() => setSettled(cron), 300);

    return () => clearTimeout(t);
  }, [cron]);

  return useQuery({
    queryKey: ["schedule-preview", settled],
    queryFn: () => api<SchedulePreview>(`/schedule/preview?cron=${encodeURIComponent(settled)}`),
    enabled: settled.trim().length > 0,
    staleTime: 30_000,
  });
}

/** Picks a schedule: the usual ones, or a cron of your own; shows the next runs. */
export function ScheduleField({ id, cron, onChange }: { id: string; cron: string; onChange: (cron: string) => void }) {
  const [preset, setPreset] = useState<SchedulePreset>(() => presetOf(cron));
  const preview = useSchedulePreview(cron);

  // A cron changed from outside (another node picked, an undo).
  useEffect(() => {
    if (cronOf(preset) !== cron) setPreset(presetOf(cron));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cron]);

  const change = (patch: Partial<SchedulePreset>) => {
    const next = { ...preset, ...patch };

    // Custom starts from what the preset wrote.
    if (patch.kind === "custom" && preset.kind !== "custom") next.cron = cronOf(preset);

    // A step the new unit doesn't divide evenly (15 minutes → "every 15 hours"): its first that does.
    if (patch.kind === "hours" && !everyHours.includes(next.every)) next.every = everyHours[0] ?? 1;

    if (patch.kind === "minutes" && !everyMinutes.includes(next.every)) next.every = 15;

    setPreset(next);
    onChange(cronOf(next));
  };

  const data = preview.data;

  return (
    <div className="flex flex-col gap-3">
      <Field label="Runs" htmlFor={id}>
        <Select id={id} value={preset.kind} onChange={(e) => change({ kind: oneOf(e.target.value, kinds) ?? "custom" })}>
          {scheduleKinds.map((k) => (
            <option key={k.kind} value={k.kind}>
              {k.label}
            </option>
          ))}
        </Select>
      </Field>
      {(preset.kind === "minutes" || preset.kind === "hours") && (
        <Field label={preset.kind === "minutes" ? "Every … minutes" : "Every … hours"} htmlFor={`${id}-every`}>
          <Select id={`${id}-every`} value={String(preset.every)} onChange={(e) => change({ every: Number(e.target.value) })}>
            {/* A step written elsewhere stays pickable. */}
            {[...new Set([...(preset.kind === "minutes" ? everyMinutes : everyHours), preset.every])]
              .sort((a, b) => a - b)
              .map((n) => (
                <option key={n} value={String(n)}>
                  {n}
                </option>
              ))}
          </Select>
        </Field>
      )}
      {preset.kind === "weekly" && (
        <Field label="On" htmlFor={`${id}-day`}>
          <Select id={`${id}-day`} value={String(preset.weekday)} onChange={(e) => change({ weekday: Number(e.target.value) })}>
            {weekdayNames.map((name, i) => (
              <option key={name} value={String(i)}>
                {name}
              </option>
            ))}
          </Select>
        </Field>
      )}
      {(preset.kind === "daily" || preset.kind === "weekdays" || preset.kind === "weekly") && (
        <Field label="At" htmlFor={`${id}-at`}>
          <TimeOfDay id={`${id}-at`} value={preset.at} onChange={(at) => change({ at })} />
        </Field>
      )}
      {preset.kind === "custom" && (
        <Field label="Cron" htmlFor={`${id}-cron`} hint="minute hour day month weekday, e.g. 0 9 * * 1-5">
          <Input id={`${id}-cron`} value={preset.cron} onChange={(e) => change({ cron: e.target.value })} className="font-mono" spellCheck={false} />
        </Field>
      )}
      <div aria-live="polite" className="text-[12px] text-subtle">
        {data?.error ? (
          <p className="text-danger">{data.error}</p>
        ) : data ? (
          <>
            <p className="text-fg-2">{data.describe}</p>
            <p>
              Next: {data.next.map((t) => when(t, data.zone)).join(" · ")} <span className="text-subtle">({data.zone})</span>
            </p>
          </>
        ) : null}
      </div>
    </div>
  );
}

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * A time of day on the 24-hour clock ("09:00"), as the schedule's summary
 * says it: a browser's own time field follows its 12-hour clock in some
 * places. An hour and a minute.
 */
function TimeOfDay({ id, value, onChange }: { id: string; value: string; onChange: (at: string) => void }) {
  const [h = "09", m = "00"] = value.split(":");
  const minutes = Array.from({ length: 60 }, (_, i) => pad(i));

  return (
    <div className="flex items-center gap-1.5">
      <Select id={id} aria-label="At, hour" value={h} onChange={(e) => onChange(`${e.target.value}:${m}`)} className="w-20">
        {Array.from({ length: 24 }, (_, i) => (
          <option key={i} value={pad(i)}>
            {pad(i)}
          </option>
        ))}
      </Select>
      <span aria-hidden="true">:</span>
      <Select aria-label="At, minute" value={m} onChange={(e) => onChange(`${h}:${e.target.value}`)} className="w-20">
        {minutes.map((mm) => (
          <option key={mm} value={mm}>
            {mm}
          </option>
        ))}
      </Select>
    </div>
  );
}
