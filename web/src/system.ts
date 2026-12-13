import { useQuery } from "@tanstack/react-query";

import { systemQuery } from "./queries";

/** Where the docs are published: `docs/<page>.md` as `<DOCS_URL>/<page>`. */
export const DOCS_URL = "https://stithy.topp.cc/docs";

/**
 * More than one person signs in here. What is about other people (assigning,
 * "My tasks", members, sharing, who a tracker's people are, who started an
 * agent) shows only then.
 */
export function useMultiUser() {
  return useQuery(systemQuery).data?.multi_user ?? false;
}
