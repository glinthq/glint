// Merriweather: the display line, the leads and the numbers, on every page but the Russian ones,
// whose cut adds Cyrillic (app/serif-ru.ts). The italic carries only what is set in it: the
// headline's second line and the keystroke's time (italic_unicodes() in scripts/assets/fonts.py).
//
// next/font names the family after the constant. Not `serif`: when the file does not load, Chrome
// on Linux takes the system's family of that name and skips the fallback below.
import localFont from "next/font/local";

export const headings = localFont({
  src: [
    { path: "./fonts/glint-serif-latin.woff2", weight: "400", style: "normal" },
    { path: "./fonts/glint-serif-italic.woff2", weight: "400", style: "italic" },
  ],
  variable: "--font-serif",
  display: "swap",
  adjustFontFallback: false,
  fallback: ["Title fallback", "Georgia", "serif"],
});
