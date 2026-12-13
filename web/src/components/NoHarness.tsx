import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { SquareTerminal } from "lucide-react";

import { sessionQuery } from "../auth";

/** Where an agent starts and no harness plugin runs: where to add one, or whom to ask. */
export function NoHarness() {
  const admin = useQuery(sessionQuery).data?.user.is_admin ?? false;

  return (
    <div role="alert" className="flex items-start gap-3 rounded-xl border border-[#6a4a1c] bg-[#221b10] p-4">
      <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-[#3a2a14] text-[#e6c16a]">
        <SquareTerminal size={18} aria-hidden="true" />
      </span>
      <div className="flex flex-col gap-1.5">
        <b className="text-[15px]">No harness is installed</b>
        <span className="text-fg-2">Stithy starts agents through harness plugins: Claude Code, pi, Oh My Pi or one you add. None is installed and on.</span>
        {admin ? (
          <span className="text-[13px] text-muted">
            Add one from the{" "}
            <Link to="/marketplace/$category" params={{ category: "agents" }} className="text-accent underline">
              marketplace
            </Link>
            , or turn one on under its{" "}
            <Link to="/marketplace/$category" params={{ category: "installed" }} className="text-accent underline">
              Installed
            </Link>
            .
          </span>
        ) : (
          <span className="text-[13px] text-muted">Ask an admin to add one from the marketplace.</span>
        )}
      </div>
    </div>
  );
}
