import { useState, type FormEvent } from "react";
import clsx from "clsx";
import { getRouteApi, useNavigate } from "@tanstack/react-router";
import { Eye, EyeOff } from "lucide-react";

import { ApiError } from "../api";
import { useLogin } from "../auth";
import { Logo } from "../components/Logo";
import { useAppHeight } from "../viewport";

const route = getRouteApi("/login");

/** The last "Remember me" choice on this device; storage may be unavailable. */
const REMEMBER_KEY = "stithy.remember-me";

const rememberedChoice = () => {
  try {
    return localStorage.getItem(REMEMBER_KEY) === "1";
  } catch {
    return false;
  }
};

export function LoginPage() {
  const { next } = route.useSearch();
  const navigate = useNavigate();
  const login = useLogin();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [remember, setRemember] = useState(rememberedChoice);
  // Little height left, as with a phone's keyboard open: the form moves up and
  // gets compact (a smaller logo, less space), so every field and the button
  // stay above the keyboard.
  const short = useAppHeight() < 560;

  const submit = (e: FormEvent) => {
    e.preventDefault();

    try {
      localStorage.setItem(REMEMBER_KEY, remember ? "1" : "0");
    } catch {
      // Not kept: the box starts unticked next time.
    }

    login.mutate(
      { username, password, remember },
      {
        // Only follow same-app paths, never an absolute URL from the query string.
        onSuccess: () => void navigate({ to: next?.startsWith("/") && !next.startsWith("//") ? next : "/" }),
      },
    );
  };

  const error =
    login.error instanceof ApiError
      ? login.error.status === 401
        ? "Wrong username or password."
        : login.error.message
      : login.error
        ? "Could not reach the server."
        : null;

  return (
    <main className="grid min-h-full lg:grid-cols-2">
      <section className="hidden flex-col justify-between border-r border-line bg-rail p-14 lg:flex">
        <div className="flex items-center gap-3">
          <Logo className="size-9" />
          <span className="font-wordmark text-[32px] font-extrabold tracking-[0.03em] uppercase">stithy</span>
        </div>
        <div className="flex max-w-lg flex-col gap-4">
          <p className="text-5xl leading-[1.04] font-bold tracking-[-0.03em]">
            Where your agents
            <br />
            do the hammering.
          </p>
          <p className="text-[17px] leading-relaxed text-muted">
            Coding agents in real terminals, moving tasks across your board through the workflow you define.
            Autonomous by design, controllable at every step.
          </p>
        </div>
        <WorkflowStrip />
      </section>
      <div className={clsx("flex justify-center px-4", short ? "items-start py-3" : "items-center py-10")}>
        <form onSubmit={submit} className="flex w-full max-w-sm flex-col">
          <div className={clsx("flex items-center lg:hidden", short ? "mb-3 gap-2.5" : "mb-8 gap-3")}>
            <Logo className={short ? "size-7" : "size-9"} />
            <span className={clsx("font-wordmark font-extrabold tracking-[0.03em] uppercase", short ? "text-[26px]" : "text-[32px]")}>
              stithy
            </span>
          </div>
          {/* On a phone the button says it: the room goes to the fields. */}
          <h1 className={clsx("sr-only", !short && "lg:not-sr-only lg:mb-6 lg:text-[26px] lg:font-bold lg:tracking-[-0.02em]")}>Sign in</h1>
          <label className={clsx("block text-muted", short ? "mb-1" : "mb-1.5")} htmlFor="username">
            Username
          </label>
          <input
            id="username"
            autoComplete="username"
            autoCapitalize="none"
            enterKeyHint="next"
            required
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            className={clsx(short ? "mb-2" : "mb-4", "h-11 w-full rounded-md border border-line-strong bg-surface px-3 text-[15px] text-fg outline-none focus:border-accent focus:shadow-[0_0_0_3px_#ff7a2f33]")}
          />
          <label className={clsx("block text-muted", short ? "mb-1" : "mb-1.5")} htmlFor="password">
            Password
          </label>
          <div className={clsx("relative", short ? "mb-1" : "mb-4")}>
            <input
              id="password"
              type={showPassword ? "text" : "password"}
              autoComplete="current-password"
              autoCapitalize="none"
              autoCorrect="off"
              enterKeyHint="go"
              spellCheck={false}
              required
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              className="h-11 w-full rounded-md border border-line-strong bg-surface pr-11 pl-3 text-[15px] text-fg outline-none focus:border-accent focus:shadow-[0_0_0_3px_#ff7a2f33]"
            />
            <button
              type="button"
              onClick={() => setShowPassword((s) => !s)}
              aria-label="Show password"
              aria-pressed={showPassword}
              title={showPassword ? "Hide password" : "Show password"}
              className="absolute inset-y-0 right-0 flex w-11 items-center justify-center rounded-r-md text-muted hover:text-fg focus-visible:text-fg focus-visible:outline-2 focus-visible:outline-accent"
            >
              {showPassword ? <EyeOff size={18} aria-hidden="true" /> : <Eye size={18} aria-hidden="true" />}
            </button>
          </div>
          <label className={clsx(short ? "mb-2" : "mb-5", "flex min-h-11 cursor-pointer items-center gap-2.5 self-start text-fg-2 select-none")}>
            <input
              type="checkbox"
              checked={remember}
              onChange={(e) => setRemember(e.target.checked)}
              className="size-4 accent-[var(--color-accent)]"
            />
            Remember me
          </label>
          {error && (
            <p role="alert" className={clsx(short ? "mb-2" : "mb-4", "rounded-md bg-[#2a1416] px-3 py-2 text-[#f2a7a7]")}>
              {error}
            </p>
          )}
          <button
            type="submit"
            disabled={login.isPending}
            className="h-12 w-full rounded-md bg-accent text-[15px] font-bold text-on-accent hover:brightness-110 disabled:opacity-60"
          >
            {login.isPending ? "Signing in…" : "Sign in"}
          </button>
        </form>
      </div>
    </main>
  );
}

/** One task's way through a workflow: agents work the steps, a person reviews before it's merged. */
const STEPS = [
  { name: "Plan", who: "agent · done", bar: "bg-done", text: "text-done" },
  { name: "Build", who: "agent · working", bar: "bg-accent", text: "text-accent", working: true },
  {
    name: "Review",
    who: "you · next",
    bar: "bg-waiting-soft outline-1 -outline-offset-1 outline-dashed outline-waiting",
    text: "text-waiting",
  },
  { name: "Merged", who: "after your OK", bar: "bg-line", text: "text-subtle", dim: true },
];

function WorkflowStrip() {
  return (
    <div className="flex max-w-lg flex-col gap-3.5 rounded-xl border border-line bg-[#0d0c0a] px-4.5 py-4">
      <div className="flex items-baseline justify-between gap-3">
        <span className="font-semibold">#42 Password reset by email</span>
        <span className="font-mono text-[11px] text-subtle">Feature workflow</span>
      </div>
      <ol aria-label="Example workflow" className="grid grid-cols-4 gap-1.5">
        {STEPS.map((s) => (
          <li key={s.name} className="flex flex-col gap-1.5">
            <div aria-hidden="true" className={`h-1 rounded-sm ${s.bar}`} />
            <span className={`text-[13px] font-semibold ${s.dim ? "text-muted" : ""}`}>{s.name}</span>
            <span className={`flex items-center gap-1.5 text-[12px] ${s.text}`}>
              {s.working && <span aria-hidden="true" className="size-[7px] animate-pulse rounded-full bg-accent" />}
              {s.who}
            </span>
          </li>
        ))}
      </ol>
    </div>
  );
}
