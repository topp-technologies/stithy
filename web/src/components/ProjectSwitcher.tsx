import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useParams, useRouterState } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronDown, Settings2 } from "lucide-react";

import { samePageIn } from "../nav";
import { Dropdown } from "./Dropdown";
import { projectsQuery } from "../queries";

/**
 * The current project; picking another keeps the page (board stays board).
 * Joined to it, the project's settings (sliders, unlike the global gear).
 */
export function ProjectSwitcher() {
  const projects = useQuery(projectsQuery);
  const navigate = useNavigate();
  const params = useParams({ strict: false });
  const leaf = useRouterState({ select: (s) => s.matches.at(-1)?.routeId ?? "" });
  const current = params.projectId ?? "";
  const known = projects.data?.some((p) => p.id === current);

  return (
    <div className="flex min-w-0 sm:min-w-32">
      <Dropdown
        aria-label="Project"
        value={known ? current : ""}
        // "All projects" once: what's shown outside a project, else the way to that page.
        options={[
          ...(known ? [] : [{ value: "", label: "All projects" }]),
          ...(projects.data ?? []).map((p) => ({ value: p.id, label: p.name })),
          ...(known ? [{ value: "__all", label: "All projects…" }] : []),
        ]}
        onChange={(value) =>
          value === "__all" || value === ""
            ? void navigate({ to: "/projects" })
            : void navigate({
                to: params.projectId ? samePageIn(leaf) : "/p/$projectId/board",
                params: { projectId: value },
              })
        }
        className={clsx(
          "flex h-9 max-w-52 min-w-0 items-center gap-2 border border-line-strong bg-surface-2/60 pr-2.5 pl-3 font-medium text-fg outline-none hover:border-[#4a4136] focus-visible:border-accent max-sm:h-11 max-sm:max-w-40",
          known ? "rounded-l-md" : "rounded-md",
        )}
      >
        <span className="min-w-0 truncate">{known ? projects.data?.find((p) => p.id === current)?.name : "All projects"}</span>
        <ChevronDown size={14} className="shrink-0 text-subtle" aria-hidden="true" />
      </Dropdown>
      {known && (
        <Link
          to="/p/$projectId/settings"
          params={{ projectId: current }}
          aria-label="Project settings"
          title="Project settings: imports, budget, sandbox, assistant"
          className="-ml-px flex h-9 shrink-0 items-center rounded-r-md border border-line-strong bg-surface-2/60 px-2.5 text-muted hover:border-[#4a4136] hover:text-fg max-sm:h-11 max-sm:px-3"
          activeProps={{ className: "!bg-accent-soft !text-[#ffb98a]" }}
        >
          <Settings2 size={15} strokeWidth={1.8} aria-hidden="true" />
        </Link>
      )}
    </div>
  );
}
