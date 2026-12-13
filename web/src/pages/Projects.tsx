import { useState } from "react";

import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { GraduationCap, Plus } from "lucide-react";
import { MembersButton } from "../team/MembersDialog";

import { sessionQuery } from "../auth";
import { useAgentGroups } from "../components/AgentStatus";
import { Badge } from "../components/Avatar";
import { DirPicker } from "../components/DirPicker";
import { Dialog } from "../components/Dialog";
import { NoRunnerNotice } from "../components/NoRunner";
import { Button, ErrorText, PageHeader, timeAgo } from "../components/ui";
import { setLastProject } from "../lastProject";
import { overviewQuery, projectsQuery, useAddProject } from "../queries";
import { stateColor } from "../stateColor";
import { tutorialLabel, useTutorial } from "../tutorial/Tour";
import { useMultiUser } from "../system";

const tileColors = ["var(--color-accent)", "var(--color-waiting)", "#7aa7c7", "var(--color-working)", "#c49bff"];

export function ProjectsPage() {
  // "Owner" says something only where others have a role too.
  const several = useMultiUser();
  const projects = useQuery(projectsQuery);
  const groups = useAgentGroups();
  const overview = useQuery(overviewQuery);
  // Steps that say little ("Ran “Arrival in Review”", edits) leave room for what happened.
  const activity = (overview.data?.activity ?? []).filter((e) => !quiet(e)).slice(0, 12);
  const add = useAddProject();
  const navigate = useNavigate();
  const [adding, setAdding] = useState(false);
  // Projects are folders on the server; only admins add them.
  const isAdmin = useQuery(sessionQuery).data?.user.is_admin ?? false;

  const stats = (id: string) => overview.data?.projects.find((x) => x.project_id === id);
  const projectName = (id: string) => projects.data?.find((x) => x.id === id)?.name ?? "";

  return (
    <div className="flex min-h-full flex-col">
      <PageHeader title="Projects">
        {isAdmin && (
          <Button variant="primary" onClick={() => setAdding(true)}>
            <Plus size={15} aria-hidden="true" /> Add project
          </Button>
        )}
      </PageHeader>
      <div className="mx-auto w-full max-w-6xl p-4 sm:p-8">
        <ErrorText error={projects.error} />
        {projects.data?.length === 0 && (
          <div className="rounded-xl border border-line bg-surface p-8 text-center">
            <p className="font-medium">No projects yet</p>
            {isAdmin ? (
              <>
                <p className="mt-1 text-subtle">Add a git repository on this server to start working with agents.</p>
                <Button variant="primary" className="mt-4" onClick={() => setAdding(true)}>
                  Add project
                </Button>
              </>
            ) : (
              <p className="mt-1 text-subtle">Ask a project owner or an admin to add you to a project.</p>
            )}
            <StartTutorial />
          </div>
        )}
        <ul className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
          {projects.data?.map((p, i) => {
            const waiting = groups.waiting.filter((g) => g.agent.project_id === p.id).length;
            const working = groups.working.filter((g) => g.agent.project_id === p.id).length;

            return (
            <li
              key={p.id}
              className={clsx(
                "relative flex min-w-0 flex-col gap-4 rounded-xl border bg-surface p-5 hover:border-[#4a4136]",
                waiting ? "border-[#5a3418]" : "border-line",
              )}
            >
              <div className="flex items-center gap-3">
                <span
                  aria-hidden="true"
                  className="flex size-10 shrink-0 items-center justify-center rounded-lg text-lg font-bold text-on-accent"
                  style={{ background: tileColors[i % tileColors.length] }}
                >
                  {p.name.charAt(0)}
                </span>
                <Link
                  to="/p/$projectId/board"
                  params={{ projectId: p.id }}
                  onClick={() => setLastProject(p.id)}
                  className="min-w-0 flex-1 after:absolute after:inset-0 after:rounded-xl"
                >
                  <p className="flex items-center gap-1.5 text-[17px] font-semibold text-fg">
                    {p.name}
                    {several && p.role === "owner" && <Badge>Owner</Badge>}
                  </p>
                  <p className="truncate font-mono text-[11px] text-subtle max-sm:hidden" title={p.path}>
                    {p.path}
                  </p>
                </Link>
              </div>
              {stats(p.id) && (
                <>
                  <StateBar states={stats(p.id)!.states} total={stats(p.id)!.tasks} />
                  {/* What the bar's colours are, without hovering it (a phone can't). */}
                  {stats(p.id)!.tasks > 0 && (
                    <ul aria-hidden="true" className="-mt-2 flex flex-wrap gap-x-3 gap-y-1 text-[12px] text-muted">
                      {stats(p.id)!.states.map((st, si, all) =>
                        st.count ? (
                          <li key={st.id} className="flex items-center gap-1.5">
                            <span className="size-2 rounded-sm" style={{ background: stateColor(si, all.length) }} />
                            {st.name} <span className="font-mono text-subtle">{st.count}</span>
                          </li>
                        ) : null,
                      )}
                    </ul>
                  )}
                  <p className="font-mono text-[12px] text-muted">
                    {stats(p.id)!.tasks} task{stats(p.id)!.tasks === 1 ? "" : "s"} · {stats(p.id)!.worktrees} worktree
                    {stats(p.id)!.worktrees === 1 ? "" : "s"}
                  </p>
                </>
              )}
              {/* Quiet projects say nothing here: "No agents running" on every card only made them taller. */}
              {(waiting > 0 || working > 0 || several) && (
              <div className="flex items-center gap-2 border-t border-line pt-3 text-[13px]">
                <span
                  aria-hidden="true"
                  className={clsx("size-2 rounded-full", waiting ? "bg-accent" : working ? "bg-working" : "bg-line-strong")}
                />
                <span className={clsx("flex-1", waiting ? "text-[#ffb98a]" : "text-muted")}>
                  {[waiting && `${waiting} need${waiting === 1 ? "s" : ""} you`, working && `${working} working`]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
              {several && <MembersButton project={p} />}
              </div>
              )}
            </li>
            );
          })}
        </ul>
        {(projects.data?.length ?? 0) > 0 && <TutorialLink />}
        {activity.length > 0 && (
          <section className="mt-10 flex flex-col gap-2.5">
            <h2 className="font-mono text-[11px] font-medium tracking-[0.1em] text-subtle">RECENT ACTIVITY</h2>
            <ul className="flex flex-col overflow-hidden rounded-xl border border-line">
              {activity.map((e) => (
                <li key={e.id} className="border-b border-line last:border-b-0">
                  <Link
                    to="/p/$projectId/tasks/$taskId"
                    params={{ projectId: e.project_id, taskId: e.task_id }}
                    className="grid grid-cols-[3.5rem_minmax(0,8rem)_minmax(0,1fr)] items-center gap-4 px-4 py-2.5 hover:bg-surface-2 max-sm:grid-cols-[3rem_minmax(0,1fr)]"
                  >
                    <span className="font-mono text-[12px] text-subtle">{timeAgo(e.created_at)}</span>
                    <span className="truncate font-mono text-[12px] text-muted max-sm:hidden">{projectName(e.project_id)}</span>
                    <span className="truncate">
                      <span className="mr-1.5 font-mono text-[12px] text-subtle">#{e.task_number}</span>
                      {e.message}
                      <span className="text-subtle"> · {e.task_title}</span>
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
      <Dialog open={adding} onClose={() => setAdding(false)} title="Add project" wide>
        <div className="flex flex-col gap-3">
          <ErrorText error={add.error} />
          <DirPicker
            pending={add.isPending}
            onPick={(path) =>
              add.mutate(path, {
                onSuccess: (project) => {
                  setAdding(false);
                  setLastProject(project.id);
                  void navigate({ to: "/p/$projectId/board", params: { projectId: project.id } });
                },
              })
            }
          />
        </div>
      </Dialog>
    </div>
  );
}

/**
 * Tasks per workflow state as one segmented bar. Hovering, focusing or
 * tapping it opens a legend with each state's count; the hovered segment's
 * row is highlighted.
 */
function StateBar({ states, total }: { states: { id: string; name: string; count: number }[]; total: number }) {
  const [hovered, setHovered] = useState<number | null>(null);

  if (total === 0) {
    return <div role="img" aria-label="No tasks yet" title="No tasks yet" className="h-2 rounded-sm bg-line" />;
  }

  return (
    <div
      tabIndex={0}
      role="img"
      aria-label={states.map((st) => `${st.name}: ${st.count}`).join(", ")}
      onMouseLeave={() => setHovered(null)}
      className="group relative z-10 -my-1.5 rounded-sm py-1.5"
    >
      <div className="flex h-2 gap-1">
        {/* Only the columns with tasks: slivers for the empty ones read as tasks too. */}
        {states.map((st, si) =>
          st.count ? (
            <span
              key={st.id}
              onMouseEnter={() => setHovered(si)}
              className="h-full min-w-1.5 rounded-sm transition-[filter] group-hover:[&:not(:hover)]:brightness-75"
              style={{ flexGrow: st.count, background: stateColor(si, states.length) }}
            />
          ) : null,
        )}
      </div>
      <div
        aria-hidden="true"
        className="pointer-events-none invisible absolute top-full left-0 z-20 mt-1 min-w-52 rounded-lg border border-line-strong bg-rail p-2 opacity-0 shadow-xl shadow-black/40 transition-opacity group-hover:visible group-hover:opacity-100 group-focus:visible group-focus:opacity-100"
      >
        <ul className="flex flex-col">
          {states.map((st, si) => (
            <li
              key={st.id}
              className={clsx(
                "flex items-center gap-2 rounded px-2 py-1 text-[13px]",
                si === hovered ? "bg-surface-2 text-fg" : st.count ? "text-fg" : "text-subtle",
              )}
            >
              <span
                className="size-2.5 shrink-0 rounded-sm"
                style={{ background: stateColor(si, states.length), opacity: st.count ? 1 : 0.35 }}
              />
              <span className="flex-1">{st.name}</span>
              <span className="font-mono text-[12px]">{st.count}</span>
              <span className="w-10 text-right font-mono text-[11px] text-subtle">
                {Math.round((st.count / total) * 100)}%
              </span>
            </li>
          ))}
        </ul>
        <p className="mt-1 border-t border-line px-2 pt-1.5 font-mono text-[11px] text-subtle">
          {total} task{total === 1 ? "" : "s"} in total
        </p>
      </div>
    </div>
  );
}

/** New here: the tutorial makes an example project and walks through it. */
function StartTutorial() {
  const tutorial = useTutorial();
  // The demo agent runs on a runner too.
  const noRunner = useQuery(sessionQuery).data?.runs_as === null;

  if (!tutorial) return null;

  return (
    <div className="mx-auto mt-6 flex max-w-md flex-col items-center gap-2 border-t border-line pt-6">
      <p className="text-subtle">New to Stithy? The tutorial makes an example project and shows you around, with a free demo agent.</p>
      {noRunner && <NoRunnerNotice />}
      <Button onClick={tutorial.start} disabled={tutorial.starting || noRunner}>
        <GraduationCap size={15} aria-hidden="true" /> {tutorialLabel(tutorial)}
      </Button>
      <ErrorText error={tutorial.startError} />
    </div>
  );
}

/** With projects already here: a small way in, while no tour shows. */
function TutorialLink() {
  const tutorial = useTutorial();

  if (!tutorial || (tutorial.state && !tutorial.state.paused && !tutorial.elsewhere)) return null;

  return (
    <p className="mt-4 flex flex-wrap items-center gap-2 text-[12.5px] text-subtle">
      <GraduationCap size={14} aria-hidden="true" />
      <button type="button" onClick={tutorial.start} disabled={tutorial.starting} className="underline hover:text-fg">
        {tutorialLabel(tutorial)}
      </button>
      {!tutorial.state && "— an example project and a tour, with a free demo agent."}
      <ErrorText error={tutorial.startError} />
    </p>
  );
}

/** An activity entry that says little on its own: an automation run on arrival, an edit. */
function quiet(e: { kind: string; message: string }): boolean {
  return e.kind === "edited" || (e.kind === "transition" && /^Ran “[^”]*”$/.test(e.message));
}
