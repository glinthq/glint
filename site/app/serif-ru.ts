// /ru/'s Merriweather: the same cut as app/serif-en.ts with the Russian letters, so the other
// pages do not carry them.
import localFont from "next/font/local";

export const headings = localFont({
  src: [
    { path: "./fonts/glint-serif-cyrillic.woff2", weight: "400", style: "normal" },
    { path: "./fonts/glint-serif-italic.woff2", weight: "400", style: "italic" },
  ],
  variable: "--font-serif",
  display: "swap",
  adjustFontFallback: false,
  fallback: ["Title fallback", "Georgia", "serif"],
});
