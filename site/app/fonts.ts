// The text and code faces, on every page. The serif has a cut for Russian and one for the rest,
// app/serif-ru.ts and app/serif-en.ts, so each page preloads only its own.
import localFont from "next/font/local";

export const mono = localFont({
  src: [
    { path: "./fonts/jetbrains-mono-400.woff2", weight: "400", style: "normal" },
    { path: "./fonts/jetbrains-mono-500.woff2", weight: "500", style: "normal" },
  ],
  variable: "--font-mono",
  display: "swap",
  adjustFontFallback: false,
  fallback: ["ui-monospace", "SF Mono", "Menlo", "Consolas", "monospace"],
});

export const sans = localFont({
  src: [{ path: "./fonts/inter.woff2", weight: "400 600", style: "normal" }],
  variable: "--font-sans",
  display: "swap",
  adjustFontFallback: false,
  fallback: ["Inter fallback", "ui-sans-serif", "system-ui", "sans-serif"],
});
