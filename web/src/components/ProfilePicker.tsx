import { useQuery } from "@tanstack/react-query";

import type { HarnessId, Profile } from "../api";
import { modelName } from "../models";
import { profilesQuery } from "../queries";
import { Select } from "./ui";

/**
 * Picks one of the user's profiles for a harness. `by` says what `value`
 * holds: the profile's id (session dialogs) or its name (workflows, which
 * may be shared between projects). "" means no profile.
 */
export function ProfilePicker({
  id,
  harness,
  value,
  onChange,
  by = "id",
}: {
  id: string;
  harness: HarnessId;
  value: string;
  onChange: (value: string, profile: Profile | undefined) => void;
  by?: "id" | "name";
}) {
  const profiles = useQuery(profilesQuery);
  const list = profiles.data?.filter((p) => p.harness === harness) ?? [];
  const known = !value || list.some((p) => p[by] === value);

  return (
    <Select
      id={id}
      value={value}
      onChange={(e) =>
        onChange(
          e.target.value,
          list.find((p) => p[by] === e.target.value),
        )
      }
    >
      <option value="">{list.length ? "No profile" : "No profile (create them in Settings)"}</option>
      {list.map((p) => (
        <option key={p.id} value={p[by]}>
          {p.name}
          {p.model ? ` · ${modelName(p.model)}` : ""}
          {p.permission_mode ? ` · ${p.permission_mode}` : ""}
        </option>
      ))}
      {/* "Missing" only once the profiles have loaded: before, every name would be. */}
      {!known && <option value={value}>{value}{profiles.isSuccess ? " (missing)" : ""}</option>}
    </Select>
  );
}

/** "Model from the profile: Opus" for the model field's hint. */
export function profileModelHint(profile: Profile | undefined, model: string): string | undefined {
  if (!profile?.model || model) return undefined;

  return `Uses the profile's model (${modelName(profile.model)}) unless you pick one.`;
}
