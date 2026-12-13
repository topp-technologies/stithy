import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";

import { sessionQuery } from "../auth";

/**
 * Says, before an agent starts, that it can't: agents run only on a runner,
 * and the person has none yet. Leads to Settings → Account → Runners.
 */
export function NoRunnerNotice({ short = false }: { short?: boolean }) {
  const me = useQuery(sessionQuery).data;

  if (!me || me.runs_as) return null;

  return (
    <p role="note" className="rounded-lg bg-waiting-soft/40 px-3 py-2 text-[12.5px] text-fg-2">
      <span className="font-medium text-waiting">You have no runner yet:</span> agents run on a machine of yours, as you.
      {!short && " Connect one, and they start there."}{" "}
      <Link to="/account" hash="runners-title" className="text-accent hover:underline">
        Connect a machine
      </Link>
    </p>
  );
}
