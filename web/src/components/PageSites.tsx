import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";

import type { PagesProvider } from "@/gen/PagesProvider";
import type { PageSiteView } from "@/gen/PageSiteView";
import { pageSitesQuery, useAddPageSite, useDeletePageSite } from "../queries";
import { ask } from "./Confirm";
import { Button, ErrorText, Field, Input } from "./ui";

/** Project settings → Connections: the sites whose pages plugins read, signed in (knowledge checks its sources there), a section per tracker plugin that reads such sites (Confluence for Jira). */
export function PageSites({ projectId, canEdit }: { projectId: string; canEdit: boolean }) {
  const sites = useQuery({ ...pageSitesQuery(projectId), enabled: canEdit });

  if (!canEdit) return null;

  return (
    <>
      <ErrorText error={sites.error} />
      {sites.data?.providers.map((p) => (
        <ProviderSites key={p.tracker} projectId={projectId} provider={p} sites={sites.data.sites.filter((s) => s.tracker === p.tracker)} />
      ))}
    </>
  );
}

function ProviderSites({ projectId, provider, sites }: { projectId: string; provider: PagesProvider; sites: PageSiteView[] }) {
  const add = useAddPageSite(projectId);
  const remove = useDeletePageSite(projectId);
  const [adding, setAdding] = useState(false);
  const [url, setUrl] = useState("");
  const [username, setUsername] = useState("");
  const [token, setToken] = useState("");
  const { label, address, username: account, token: tokenField } = provider.pages;
  const id = `pages-${provider.tracker}`;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    add.mutate(
      { tracker: provider.tracker, url, username, token },
      {
        onSuccess: () => {
          setAdding(false);
          setUrl("");
          setUsername("");
          setToken("");
        },
      },
    );
  };

  const del = async (siteId: string, site: string) => {
    if (await ask({ title: `Remove ${site}?`, text: "Its pages are no longer checked.", confirm: "Remove", danger: true })) remove.mutate(siteId);
  };

  return (
    <section aria-label={label} className="mt-3 flex flex-col gap-3 rounded-xl border border-line bg-surface p-4">
      <div className="flex items-baseline justify-between gap-2">
        <h3 className="font-medium">{label}</h3>
        {!adding && (
          <Button variant="ghost" onClick={() => setAdding(true)}>
            <Plus size={14} aria-hidden="true" /> Add a site
          </Button>
        )}
      </div>
      <p className="text-[12.5px] text-subtle">Plugins read pages on these sites signed in with the account below, e.g. knowledge checks the pages it cites by their version. Without one, pages that need signing in can't be read.</p>
      <ErrorText error={remove.error} />
      {sites.length > 0 && (
        <ul aria-label={`${label} sites`} className="flex flex-col gap-1">
          {sites.map((s) => (
            <li key={s.id} className="flex min-h-9 items-center gap-2 text-[13px]">
              <span className="min-w-0 flex-1 truncate text-fg-2">{s.url}</span>
              <span className="min-w-0 shrink truncate text-[12px] text-subtle">{s.username || "access token"}</span>
              <Button variant="ghost" aria-label={`Remove ${s.url}`} onClick={() => void del(s.id, s.url)}>
                <Trash2 size={14} aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      )}
      {adding && (
        <form aria-label={`Add a ${label} site`} onSubmit={submit} className="flex flex-col gap-3">
          <Field label={address.label} htmlFor={`${id}-url`} hint={address.hint}>
            <Input id={`${id}-url`} type="url" required placeholder={address.placeholder} value={url} onChange={(e) => setUrl(e.target.value)} />
          </Field>
          <div className="grid gap-3 sm:grid-cols-2">
            {account && (
              <Field label={account.label} htmlFor={`${id}-user`} hint={account.hint}>
                <Input id={`${id}-user`} autoComplete="off" type={account.email ? "email" : "text"} required={account.required} placeholder={account.placeholder} value={username} onChange={(e) => setUsername(e.target.value)} />
              </Field>
            )}
            <Field label={tokenField.label} htmlFor={`${id}-token`} hint={tokenField.hint}>
              <Input id={`${id}-token`} type="password" autoComplete="new-password" required value={token} onChange={(e) => setToken(e.target.value)} />
            </Field>
          </div>
          <ErrorText error={add.error} />
          <div className="flex justify-end gap-2">
            <Button onClick={() => setAdding(false)}>Cancel</Button>
            <Button type="submit" variant="primary" disabled={add.isPending}>
              {add.isPending ? "Signing in…" : "Sign in and save"}
            </Button>
          </div>
        </form>
      )}
    </section>
  );
}
