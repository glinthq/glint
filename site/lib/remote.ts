// What the server reads from other addresses while it runs: the release and its notes, the extension
// store's index, the stats' tracker.
//
// A value is fresh for five minutes. Older, it is used at once while a new one is fetched in
// the background, and a failed fetch keeps the last good value for up to a day. Before any
// value has arrived, the pages go without it: nothing shows a number it does not have.

const FRESH_MS = 5 * 60 * 1000;
const STALE_MS = 24 * 60 * 60 * 1000;
/** How long a request waits for the first value before the page goes without it. */
const FIRST_WAIT_MS = 2500;
/** A failed fetch is not tried again sooner than this. */
const RETRY_MS = 15 * 1000;

type Entry<T> = {
  value: T | null;
  at: number;
  /** When the last fetch failed: the next waits `retryMs` after it. */
  failedAt: number;
  pending: Promise<T | null> | null;
};

type SourceOptions<T> = {
  url: string;
  parse: (text: string) => T;
  fetchImpl?: typeof fetch;
  now?: () => number;
  freshMs?: number;
  staleMs?: number;
  firstWaitMs?: number;
  retryMs?: number;
  /** Where a failed fetch is reported; console.error by default. */
  log?: (message: string) => void;
  /** What the log calls the value: `release source` by default. */
  name?: string;
};

/**
 * A value read from `url`: `get()` answers with the freshest good value it has, by the rules
 * above. Entries live on `globalThis`, so every part of the server that asks for the same
 * address shares one value.
 */
export function createSource<T>(options: SourceOptions<T>) {
  const fetchImpl = options.fetchImpl ?? fetch;
  const now = options.now ?? Date.now;
  const freshMs = options.freshMs ?? FRESH_MS;
  const staleMs = options.staleMs ?? STALE_MS;
  const firstWaitMs = options.firstWaitMs ?? FIRST_WAIT_MS;
  const retryMs = options.retryMs ?? Math.min(RETRY_MS, freshMs);
  const entry: Entry<T> = { value: null, at: 0, failedAt: -Infinity, pending: null };

  function refresh(): Promise<T | null> {
    if (entry.pending) return entry.pending;
    entry.pending = (async () => {
      try {
        const response = await fetchImpl(options.url, {
          headers: { "User-Agent": "tryglint.dev" },
          cache: "no-store",
          signal: AbortSignal.timeout(10_000),
        });
        if (!response.ok) throw new Error(`${options.url}: ${response.status}`);
        const value = options.parse(await response.text());
        entry.value = value;
        entry.at = now();
        entry.failedAt = -Infinity;
        return value;
      } catch (error) {
        entry.failedAt = now();
        // The page goes on without the value; the log says why.
        (options.log ?? console.error)(`${options.name ?? "release source"} ${options.url}: ${(error as Error).message}`);
        return null;
      } finally {
        entry.pending = null;
      }
    })();
    return entry.pending;
  }

  /** Whether the value may still be shown. */
  const usable = () => entry.value !== null && now() - entry.at < staleMs;

  return {
    async get(): Promise<T | null> {
      if (usable()) {
        if (now() - entry.at >= freshMs && now() - entry.failedAt >= retryMs) {
          void refresh();
        }
        return entry.value;
      }
      // Nothing to show: wait a little for a value, then go without one.
      if (!entry.pending && now() - entry.failedAt < retryMs) return null;
      const fetched = refresh();
      const timeout = new Promise<null>((resolve) => {
        const timer = setTimeout(() => resolve(null), firstWaitMs);
        timer.unref?.();
      });
      await Promise.race([fetched, timeout]);
      return usable() ? entry.value : null;
    },
  };
}

/** The fresh window, shortened by `GLINT_RELEASE_FRESH_SECONDS` for the tests. */
export function freshMs(): number {
  const seconds = Number(process.env.GLINT_RELEASE_FRESH_SECONDS);
  return Number.isFinite(seconds) && seconds > 0 ? seconds * 1000 : FRESH_MS;
}

/** One source per address, shared on `globalThis` by every bundle of the server. */
export function shared<T>(key: string, make: () => ReturnType<typeof createSource<T>>) {
  const store = ((globalThis as Record<string, unknown>).__glintSources ??= new Map()) as Map<
    string,
    ReturnType<typeof createSource<T>>
  >;
  let source = store.get(key);
  if (!source) {
    source = make();
    store.set(key, source);
  }
  return source;
}
