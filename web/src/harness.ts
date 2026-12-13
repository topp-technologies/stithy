import { useQuery } from "@tanstack/react-query";

import type { HarnessId } from "./gen";
import { harnessCatalog, preferredHarness } from "./harnessCatalog";
import { harnessesQuery, projectsQuery } from "./queries";

export { harnessCatalog, harnessDescriptor, harnessName, harnessOf, preferredHarness, shortHarnessName } from "./harnessCatalog";

/** Whether the project is the tutorial's example project. */
export function useIsExample(projectId: string | undefined): boolean {
  const projects = useQuery(projectsQuery);

  return !!projectId && !!projects.data?.find((p) => p.id === projectId)?.tutorial;
}

/**
 * The harnesses to offer in a project: those only for the tutorial (the
 * demo agent) only in the tutorial's example project, and first there.
 */
export function useHarnesses(projectId: string | undefined) {
  const query = useQuery(harnessesQuery);
  const example = useIsExample(projectId);

  const data = query.data
    ?.filter((h) => example || !h.descriptor.tutorial_only)
    .sort((a, b) => Number(b.descriptor.tutorial_only) - Number(a.descriptor.tutorial_only));

  const first: HarnessId = (example ? harnessCatalog().find((h) => h.tutorial_only)?.id : undefined) ?? preferredHarness();

  return { ...query, data, example, first };
}
