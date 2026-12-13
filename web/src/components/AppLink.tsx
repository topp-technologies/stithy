import type { ReactNode } from "react";
import { Link, useParams } from "@tanstack/react-router";
import { useQuery } from "@tanstack/react-query";

import { getLastProject } from "../lastProject";
import { isProjectApp, type AppEntry } from "../nav";
import { projectsQuery } from "../queries";

/** Links to an app in the current project, else the last used one, else the first. */
export function AppLink({
  app,
  className,
  activeClassName,
  children,
  onClick,
  current,
  ...rest
}: {
  app: AppEntry["app"];
  /** Whether it is the app shown, when the caller knows better than the address (a panel beside the board). */
  current?: boolean;
  className?: string;
  activeClassName?: string;
  children: ReactNode;
  onClick?: () => void;
  "aria-label"?: string;
  title?: string;
}) {
  const params = useParams({ strict: false });
  const projects = useQuery(projectsQuery).data;
  const last = getLastProject();
  const known = projects ? projects.find((p) => p.id === last)?.id : last;
  const projectId = params.projectId ?? known ?? projects?.[0]?.id;
  // From the address, unless the caller says which is current (then only that one is).
  const told = current ? ("page" as const) : undefined;
  const active = { className: activeClassName, "aria-current": "page" as const };
  // The router marks a link under the address as current; when told, only its exact page is
  // (Agents isn't current for an agent's panel beside the board).
  const matching = current === undefined ? undefined : { exact: true };

  if (app === "settings") {
    return (
      <Link to="/settings" className={className} activeProps={active} activeOptions={matching} aria-current={told} onClick={onClick} {...rest}>
        {children}
      </Link>
    );
  }

  if (!projectId) {
    return (
      <Link to="/projects" className={className} onClick={onClick} {...rest}>
        {children}
      </Link>
    );
  }

  if (!isProjectApp(app)) {
    return (
      <Link
        /* SAFETY: a plugin's page (`views/<plugin>/<view>`, see useApps); typed links know only Stithy's own. */
        to={`/p/${projectId}/${app}` as never}
        className={className}
        activeProps={active}
        activeOptions={matching}
        aria-current={told}
        onClick={onClick}
        {...rest}
      >
        {children}
      </Link>
    );
  }

  return (
    <Link
      to={`/p/$projectId/${app}`}
      params={{ projectId }}
      className={className}
      activeProps={active}
      activeOptions={matching}
      aria-current={told}
      onClick={onClick}
      {...rest}
    >
      {children}
    </Link>
  );
}
