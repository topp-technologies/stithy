import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { allRunnersQuery, connectCommand, runnersQuery, useDefaultRunner, usePairingCode, useRenameRunner, useRevokeRunner } from "../runners";
import { Badge } from "./Avatar";
import { ask } from "./Confirm";
import { CopyText } from "./CopyText";
import { Button, ErrorText, Input, timeAgo } from "./ui";
import type { RunnerInfo } from "../gen/RunnerInfo";

/** Settings → Account → Runners: the machines one's agents run on, as oneself. */
export function RunnersSection() {
  const runners = useQuery(runnersQuery).data ?? [];

  return (
    <section className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-4" aria-labelledby="runners-title" data-testid="runners">
      <h2 id="runners-title" className="text-[11px] tracking-wide text-subtle">
        RUNNERS
      </h2>
      <p className="text-[13px] text-muted">
        A runner runs your agents on a machine of yours, as you: with your tools, your sign-in to the agents and your git identity, in a checkout of its own.{" "}
        {runners.length === 0 && "Agents run only on runners: connect one, and yours can start."}
      </p>
      {runners.map((r) => (
        <RunnerRow key={r.id} runner={r} several={runners.length > 1} />
      ))}
      <ConnectMachine />
    </section>
  );
}

function state(r: RunnerInfo): string {
  if (r.online) return r.host ? `Online · ${r.os_user ?? ""}@${r.host}` : "Online";

  return r.last_seen_at ? `Offline · seen ${timeAgo(r.last_seen_at)}` : "Never connected";
}

function RunnerRow({ runner, several, showOwner }: { runner: RunnerInfo; several: boolean; showOwner?: string }) {
  const rename = useRenameRunner();
  const makeDefault = useDefaultRunner();
  const revoke = useRevokeRunner();
  const [name, setName] = useState<string | null>(null);

  return (
    <div role="group" aria-label={runner.name} className="flex flex-col gap-2 rounded-lg border border-line px-3 py-2.5">
      <div className="flex flex-wrap items-center gap-2">
        <span aria-hidden="true" className={runner.online ? "size-2 rounded-full bg-done" : "size-2 rounded-full bg-subtle"} />
        {name === null ? (
          <span className="font-medium">{runner.name}</span>
        ) : (
          <form
            className="flex min-w-0 flex-[1_1_16rem] gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              rename.mutate({ id: runner.id, name }, { onSuccess: () => setName(null) });
            }}
          >
            <Input aria-label="Name" value={name} autoFocus onChange={(e) => setName(e.target.value)} className="min-w-0 flex-1" />
            <Button type="submit" variant="primary" disabled={rename.isPending || name.trim() === ""}>
              Save
            </Button>
          </form>
        )}
        {several && runner.is_default && <Badge tone="accent">Default</Badge>}
        {showOwner && <span className="text-[12px] text-subtle">{showOwner}</span>}
        <span className="text-[12px] text-subtle">{state(runner)}</span>
        {runner.version && <span className="font-mono text-[11px] text-subtle">{runner.version}</span>}
      </div>
      <div className="flex flex-wrap gap-2">
        {several && !runner.is_default && !showOwner && (
          <Button variant="ghost" onClick={() => makeDefault.mutate(runner.id)} disabled={makeDefault.isPending}>
            Make default
          </Button>
        )}
        {name === null && !showOwner && (
          <Button variant="ghost" onClick={() => setName(runner.name)}>
            Rename
          </Button>
        )}
        <Button
          variant="ghost"
          onClick={async () => {
            if (await ask({ title: `Remove ${runner.name}?`, text: "It can't connect again until it is paired anew.", confirm: "Remove", danger: true })) revoke.mutate(runner.id);
          }}
          disabled={revoke.isPending}
        >
          Remove
        </Button>
      </div>
      <ErrorText error={rename.error ?? makeDefault.error ?? revoke.error} />
    </div>
  );
}

/** A code and the command that pairs a machine with it. */
export function ConnectMachine({ userId, label = "Connect a machine" }: { userId?: string; label?: string }) {
  const code = usePairingCode();

  return (
    <div className="flex flex-col gap-2">
      {code.data ? (
        <div className="flex flex-col gap-2 rounded-lg bg-surface-2 px-3 py-2.5" data-testid="pairing-code">
          <p className="text-[13px]">
            On the machine, as the account the agents should run as, run this within 15 minutes (the code works once). It stays connected; run it as a service to keep it so (the docs: Installing Stithy → Runners).
          </p>
          <CopyText text={connectCommand(code.data.code)} />
        </div>
      ) : (
        <div>
          <Button onClick={() => code.mutate(userId)} disabled={code.isPending}>
            {label}
          </Button>
        </div>
      )}
      <ErrorText error={code.error} />
    </div>
  );
}

/** Everyone's runners, for admins (Settings → Users). */
export function AllRunners({ nameOf }: { nameOf: (userId: string) => string }) {
  const runners = useQuery(allRunnersQuery).data ?? [];

  if (runners.length === 0) return null;

  return (
    <section className="flex flex-col gap-2" aria-label="Runners" data-testid="all-runners">
      <h2 className="text-[11px] tracking-wide text-subtle">RUNNERS</h2>
      {runners.map((r) => (
        <RunnerRow key={r.id} runner={r} several={false} showOwner={nameOf(r.user_id)} />
      ))}
    </section>
  );
}
