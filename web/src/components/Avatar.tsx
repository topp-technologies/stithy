import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import clsx from "clsx";

import type { User } from "../api";
import { avatarsQuery, displayName, fullName } from "../users";

/** "Anna Berg" → "AB", "bob" → "BO". */
export function initials(user: Pick<User, "username" | "display_name">): string {
  const words = displayName(user).trim().split(/\s+/).filter(Boolean);
  const letters = words.length > 1 ? (words[0]?.[0] ?? "") + (words.at(-1)?.[0] ?? "") : displayName(user).slice(0, 2);

  return letters.toUpperCase();
}

/** A colour per person, so the initials of two people differ at a glance; none is the yellow of waiting or the orange accent. */
const PEOPLE_COLORS = ["#7fb2ff", "#f28dc6", "#4fd1b5", "#c9b6ff", "#5ccfe6", "#ff9e9e", "#b5d96a", "#e0a8ff"];

export function personColor(user: Someone): string {
  let h = 0;

  for (const c of user.id ?? user.username) h = (h * 31 + c.charCodeAt(0)) >>> 0;

  return PEOPLE_COLORS[h % PEOPLE_COLORS.length]!;
}

type Someone = Pick<User, "username" | "display_name"> & { id?: string };

/** Someone's picture, else their initials. A picture shows alone: through its transparent parts, no circle or initials. */
export function Avatar({ user, className }: { user: Someone; className?: string }) {
  const version = useQuery(avatarsQuery).data?.[user.id ?? ""];
  // The version of the picture that loaded: until then (and if it fails), the initials.
  const [loaded, setLoaded] = useState<number | null>(null);
  const shown = version !== undefined && loaded === version;

  return (
    <span
      aria-hidden="true"
      // The name on hover: on a card the initials are all one sees.
      title={displayName(user)}
      data-color={personColor(user)}
      className={clsx("relative flex size-8 shrink-0 items-center justify-center overflow-hidden rounded-full text-[11px] font-semibold", className)}
      style={{ color: personColor(user), background: shown ? "transparent" : `${personColor(user)}33` }}
    >
      {!shown && initials(user)}
      {version !== undefined && (
        <img
          key={version}
          src={`/api/users/${user.id}/avatar?v=${version}`}
          alt=""
          className="absolute inset-0 size-full object-cover"
          onLoad={() => setLoaded(version)}
          onError={(e) => {
            e.currentTarget.hidden = true;
            setLoaded(null);
          }}
        />
      )}
    </span>
  );
}

/** Someone shown by their picture alone, named on hover and to screen readers ("Anna Berg · anna"). */
export function PersonIcon({ user, label, className }: { user: Someone; label?: string; className?: string }) {
  const name = label ?? fullName(user);

  return (
    <span role="img" aria-label={name} title={name} className="inline-flex shrink-0 align-middle">
      <Avatar user={user} className={className ?? "!size-4 !text-[7.5px]"} />
    </span>
  );
}

/** Small pill for "Admin", "Owner", "Disabled" and the like. */
export function Badge({ children, tone = "plain" }: { children: string; tone?: "plain" | "accent" | "warn" }) {
  return (
    <span
      className={clsx(
        "rounded px-1.5 py-px text-[11px] font-medium",
        tone === "plain" && "bg-surface-2 text-muted",
        tone === "accent" && "bg-accent-soft text-accent",
        tone === "warn" && "bg-waiting-soft text-waiting",
      )}
    >
      {children}
    </span>
  );
}
