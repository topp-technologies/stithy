import { useQuery } from "@tanstack/react-query";

import type { AgentSession } from "../api";
import { useMultiUser } from "../system";
import { starterName } from "../models";
import { fullName, usersQuery } from "../users";
import { PersonIcon } from "./Avatar";

/**
 * Who started an agent, by their picture, where several people sign in: a
 * person, or for whom an automation started it (named on hover).
 */
export function StartedBy({ session, className }: { session: Pick<AgentSession, "user_id" | "started_by">; className?: string }) {
  const several = useMultiUser();
  const users = useQuery({ ...usersQuery, enabled: several }).data;
  const user = several && session.user_id ? users?.find((u) => u.id === session.user_id) : undefined;

  if (!user) return null;
  const automation = session.started_by?.startsWith("automation:") ? starterName(session.started_by) : null;
  const label = automation ? `Started by ${automation}, for ${fullName(user)}` : `Started by ${fullName(user)}`;

  return <PersonIcon user={user} label={label} className={className} />;
}
