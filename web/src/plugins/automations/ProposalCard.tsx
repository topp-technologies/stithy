import { useState, type FormEvent } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { MessageSquareReply, PencilRuler, X, Zap } from "lucide-react";

import { api } from "../../api";
import { goAt } from "./nav";
import { proposalQuery } from "./queries";
import type { AutomationProposal } from "./types";
import { flowLine, triggerOf, triggersOf } from "./flow";
import { triggerText } from "./Fields";
import { Text } from "./Text";
import { Button, ErrorText, Textarea } from "../../components/ui";

/** An automation the assistant proposed: what it does, and Open in the editor / Reply / Discard. */
export function AutomationProposalCard({ projectId, proposal }: { projectId: string; proposal: AutomationProposal }) {
  const qc = useQueryClient();
  const [replying, setReplying] = useState(false);
  const [text, setText] = useState("");

  const discard = useMutation({
    mutationFn: () => api(`/projects/${projectId}/automations/proposal`, { method: "DELETE" }),
    onSuccess: () => qc.setQueryData(proposalQuery(projectId).queryKey, null),
  });

  const reply = useMutation({
    mutationFn: (body: string) => api(`/projects/${projectId}/automations/proposal/reply`, { method: "POST", body: { text: body } }),
  });

  const send = (e: FormEvent) => {
    e.preventDefault();

    if (!text.trim()) return;
    // Closed at once: the answer comes back as a new proposal or in the conversation.
    setReplying(false);
    reply.mutate(text, { onSuccess: () => setText(""), onError: () => setReplying(true) });
  };

  const when = triggersOf(proposal.flow).map((t) => triggerText(triggerOf(t))).join(", or ");
  const steps = flowLine(proposal.flow);

  const editor = `${proposal.automation_id ?? "new"}?proposal`;

  return (
    <section aria-label="Proposed automation" className="flex flex-col gap-2 rounded-xl border border-accent bg-[#2a1d12] px-3.5 py-3">
      <div className="flex items-center gap-2">
        <Zap size={15} className="text-accent" aria-hidden="true" />
        <b className="min-w-0 flex-1 break-words">
          {proposal.automation_id ? `Proposed change to ${proposal.name}` : `Proposed automation: ${proposal.name}`}
        </b>
      </div>
      <p className="text-[12.5px] break-words text-[#cfa98a]" aria-label="What it does">
        {when}: {steps}
      </p>
      {proposal.summary && (
        <div className="max-h-32 overflow-y-auto text-[13px] text-fg-2">
          <Text>{proposal.summary}</Text>
        </div>
      )}
      <ErrorText error={discard.error ?? reply.error} />
      {reply.isSuccess && (
        <p role="status" className="text-[12.5px] text-fg-2">
          Sent. The assistant is revising it; the new proposal replaces this one.
        </p>
      )}
      {replying ? (
        <form onSubmit={send} className="flex flex-col gap-2">
          <Textarea
            rows={3}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              // As in the conversation: Enter sends, Shift+Enter starts a new line.
              if (e.key === "Enter" && !e.shiftKey) send(e);
            }}
            aria-label="Your answer to the proposal"
            placeholder="Run it on weekdays only, and…"
            autoFocus
          />
          <div className="flex justify-end gap-2">
            <Button onClick={() => setReplying(false)}>Cancel</Button>
            <Button type="submit" variant="primary" disabled={!text.trim() || reply.isPending}>
              Send
            </Button>
          </div>
        </form>
      ) : (
        <div className="flex flex-wrap justify-end gap-2">
          {proposal.session_id && (
            <Button onClick={() => setReplying(true)}>
              <MessageSquareReply size={14} aria-hidden="true" /> Reply
            </Button>
          )}
          <Button onClick={() => discard.mutate()} disabled={discard.isPending}>
            <X size={14} aria-hidden="true" /> Discard
          </Button>
          <Button variant="primary" onClick={() => goAt(editor)}>
            <PencilRuler size={14} aria-hidden="true" /> Open in the editor
          </Button>
        </div>
      )}
    </section>
  );
}
