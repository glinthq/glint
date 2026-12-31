"use client";
// The island of the catalog's pages. The server has drawn everything in it, and nothing here draws it again: the script
// (lib/fitting-room.ts) hides, marks and dresses what is there. It comes by itself, so that the page of an extension that
// is not tried on, which has the same route as a pack's, does not load it.
import { useEffect, useRef } from "react";

import type { Room } from "@/lib/fitting-room";

export function FittingRoom({ room, light, children }: { room: Room; light: boolean; children: React.ReactNode }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const gone = new AbortController();
    void import("@/lib/fitting-room").then(({ open }) => { if (!gone.signal.aborted) open(root.current!, room, gone.signal); });
    return () => gone.abort();
  }, [room]);
  return <div ref={root} className="x-room" data-light={light ? "" : undefined}>{children}</div>;
}
