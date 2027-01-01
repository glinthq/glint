"use client";
// Copies a command and says so for two seconds. The server's HTML has it hidden until this island
// has started, so it never shows as a control that does nothing. Each click is a `copy` event for
// the stats, by the command's key.
import { lazy, useEffect, useState, useSyncExternalStore } from "react";
import { send } from "@/lib/track";

// The navigation and clipboard controls share one client entry on all routes.
export { Footer } from "./footer";
export { Menu } from "./menu";

// The archive is only needed on the release notes page.
const Archive = lazy(() => import("./release-list"));

export function ReleaseList(props: React.ComponentProps<typeof Archive>) {
  return <Archive {...props} />;
}

const never = () => () => {};

export function CopyButton({ text, label, done, command }: {
  text: string;
  label: string;
  done: string;
  /** The command's key in the stats: `linux-install`, `xattr`, `shasum`, `sha256sum`, `get-filehash` … */
  command: string;
}) {
  // False in the server's HTML, true once the island runs in the browser.
  const ready = useSyncExternalStore(never, () => true, () => false);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);
  return (
    // What buttonVariants({ variant: "outline", size: "xs" }) gives: the browser would download its library.
    <button
      type="button"
      className="copy pill line xs"
      data-ready={ready ? "" : undefined}
      onClick={() => {
        send("copy", { command });
        navigator.clipboard?.writeText(text).then(() => setCopied(true), () => {});
      }}
    >
      {copied ? done : label}
    </button>
  );
}

// A browser may have a share sheet and still refuse to open it.
let refused = false;

/** Sends the page to its reader's own computer: the share sheet where the browser has one, and an
 * email to fill in otherwise, which is also all it is before this island starts. */
export function ShareLink({ url, children }: { url: string; children: React.ReactNode }) {
  return (
    <a
      href={`mailto:?subject=Glint&body=${encodeURIComponent(url)}`}
      onClick={(event) => {
        if (!navigator.share || refused) return;
        event.preventDefault();
        const link = event.currentTarget;
        navigator.share({ url }).catch((error: DOMException) => {
          // Closing the sheet rejects too, and there is nothing to say about it.
          if (error.name === "AbortError") return;
          refused = true;
          link.click();
        });
      }}
    >
      {children}
    </a>
  );
}
