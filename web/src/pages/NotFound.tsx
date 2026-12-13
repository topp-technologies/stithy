import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";

import { getLastProject } from "../lastProject";
import { projectsQuery } from "../queries";

/** A path no page has: inside the app's frame, with a way back to a board (the project of the path, else the last one). */
export function NotFoundPage() {
  const projects = useQuery(projectsQuery);
  const inPath = /^\/p\/([^/]+)/.exec(window.location.pathname)?.[1];
  const project = projects.data?.find((p) => p.id === inPath) ?? projects.data?.find((p) => p.id === getLastProject());

  return (
    <div className="mx-auto flex max-w-md flex-col items-center gap-3 px-4 py-16 text-center">
      <h1 className="text-[17px] font-semibold">Nothing here</h1>
      <p className="text-muted">
        There's no page at <span className="font-mono text-fg-2 break-all">{window.location.pathname}</span>. Boards, agents
        and reviews are inside a project.
      </p>
      <div className="flex flex-wrap justify-center gap-x-5">
        {project && (
          <Link to="/p/$projectId/board" params={{ projectId: project.id }} className="text-accent hover:underline max-sm:py-2.5">
            Go to the {project.name} board
          </Link>
        )}
        <Link to="/projects" className="text-accent hover:underline max-sm:py-2.5">
          Go to the projects
        </Link>
      </div>
    </div>
  );
}
