import { useEffect, useState } from "react";
import { Bell, BellOff, Send } from "lucide-react";

import { ApiError } from "../api";
import { currentSubscription, disablePush, enablePush, pushSupport, sendTestPush, syncPush } from "../push";
import { Button } from "./ui";

type Status = "loading" | "off" | "on" | "denied";

function message(e: Error | null): string {
  if (e instanceof ApiError) return e.message;

  if (e?.message === "dismissed") return "Notifications were not allowed.";

  if (e?.name === "NotAllowedError") return "Notifications are blocked for this site.";

  // The browser's own reason, e.g. that a private window has no push.
  return e?.message ? `This browser could not turn notifications on: ${e.message}` : "This browser could not turn notifications on.";
}

/** Settings section: Web Push notifications on this device. */
export function NotificationSettings() {
  const support = pushSupport();
  const [status, setStatus] = useState<Status>("loading");
  const [sub, setSub] = useState<PushSubscription | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; error?: boolean } | null>(null);

  useEffect(() => {
    if (support !== "supported") return;
    let live = true;
    (async () => {
      const existing = await currentSubscription().catch(() => null);

      if (!live) return;

      if (existing && Notification.permission === "granted") {
        setSub(existing);
        setStatus("on");
        // The server may have dropped it (or its key changed); register it again.
        syncPush(existing)
          .then((s) => live && setSub(s))
          .catch(() => {});
      } else {
        setStatus(Notification.permission === "denied" ? "denied" : "off");
      }
    })();

    return () => {
      live = false;
    };
  }, [support]);

  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setNote(null);

    try {
      await action();
    } catch (e) {
      if (e instanceof Error && e.message === "denied") setStatus("denied");
      else setNote({ text: message(e instanceof Error ? e : null), error: true });
    } finally {
      setBusy(false);
    }
  };

  const turnOn = () =>
    run(async () => {
      setSub(await enablePush());
      setStatus("on");
    });

  const turnOff = () =>
    run(async () => {
      if (sub) await disablePush(sub);
      setSub(null);
      setStatus("off");
    });

  const test = () =>
    run(async () => {
      const n = await sendTestPush();
      setNote(
        n > 0
          ? { text: `Sent to ${n} ${n === 1 ? "device" : "devices"}. It should show up in a moment.` }
          : { text: "The push service did not take the notification. Try turning notifications off and on.", error: true },
      );
    });

  return (
    <>
      <p className="text-[12px] text-subtle">
        Get a notification on this device when something below happens, also while Stithy is closed. This is set per
        device and browser; what you're told about is set once, below.
      </p>
      <div className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-3">
        <div className="flex flex-wrap items-center gap-3">
          <div className="flex min-w-44 flex-1 items-center gap-2.5">
            {status === "on" ? (
              <Bell size={17} className="shrink-0 text-accent" aria-hidden="true" />
            ) : (
              <BellOff size={17} className="shrink-0 text-subtle" aria-hidden="true" />
            )}
            <p className="font-medium">
              {support !== "supported"
                ? "Not available here"
                : status === "on"
                  ? "On for this device"
                  : status === "denied"
                    ? "Blocked"
                    : status === "off"
                      ? "Off for this device"
                      : "Checking…"}
            </p>
          </div>
          {support === "supported" && status === "on" && (
            <div className="flex flex-wrap gap-2">
              <Button onClick={test} disabled={busy}>
                <Send size={14} aria-hidden="true" /> Send a test
              </Button>
              <Button variant="ghost" onClick={turnOff} disabled={busy}>
                Turn off
              </Button>
            </div>
          )}
          {support === "supported" && status === "off" && (
            <Button variant="primary" onClick={turnOn} disabled={busy}>
              <Bell size={14} aria-hidden="true" /> Turn on
            </Button>
          )}
        </div>
        {support === "ios-browser" && (
          <p className="text-[12px] text-muted">
            On iPhone and iPad, notifications only work in the installed app: tap Share, then “Add to Home Screen”, open
            Stithy from there and turn them on in its settings.
          </p>
        )}
        {support === "insecure" && (
          <p className="text-[12px] text-muted">Notifications need Stithy to be served over HTTPS.</p>
        )}
        {support === "unsupported" && <p className="text-[12px] text-muted">This browser can't show web notifications.</p>}
        {support === "supported" && status === "denied" && (
          <p className="text-[12px] text-muted">
            Notifications are blocked for this site. Allow them in the browser's site settings, then reload this page.
          </p>
        )}
        {note && (
          <p role={note.error ? "alert" : "status"} className={note.error ? "text-[12px] text-[#f2a7a7]" : "text-[12px] text-muted"}>
            {note.text}
          </p>
        )}
      </div>
    </>
  );
}
