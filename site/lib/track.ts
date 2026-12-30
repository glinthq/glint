type Tracker = { track: (name: string, data: Record<string, string>) => unknown };

/**
 * One event through Umami's tracker, if the page has it and it has started. The tracker sends
 * it with `keepalive` and holds nothing: a click on a link goes on at once, and a failure of the
 * stats is never the page's.
 */
export function send(name: string, data: Record<string, string>) {
  try {
    void (window as Window & { umami?: Tracker }).umami?.track(name, data);
  } catch {
    // The stats are not the page's business.
  }
}
