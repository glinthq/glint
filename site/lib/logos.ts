// The logos of the projects that the catalog's extensions connect to. They belong to their owners;
// where each file comes from is in content/logos/README.md. Some have another file for the dark
// look.
import type { StaticImageData } from "next/image";

import atlassian from "@/content/logos/atlassian.svg";
import biome from "@/content/logos/biome.svg";
import chrome from "@/content/logos/chrome.svg";
import context7Dark from "@/content/logos/context7-dark.svg";
import context7 from "@/content/logos/context7.svg";
import figma from "@/content/logos/figma.svg";
import githubDark from "@/content/logos/github-dark.svg";
import github from "@/content/logos/github.svg";
import linearDark from "@/content/logos/linear-dark.svg";
import linear from "@/content/logos/linear.svg";
import notion from "@/content/logos/notion.svg";
import playwright from "@/content/logos/playwright.svg";
import prettier from "@/content/logos/prettier.svg";
import ruff from "@/content/logos/ruff.svg";
import sentryDark from "@/content/logos/sentry-dark.svg";
import sentry from "@/content/logos/sentry.svg";
import stripe from "@/content/logos/stripe.svg";
import typescript from "@/content/logos/typescript.svg";

export type Logo = { light: StaticImageData; dark?: StaticImageData };

export const LOGOS: Record<string, Logo> = {
  atlassian: { light: atlassian },
  biome: { light: biome },
  chrome: { light: chrome },
  context7: { light: context7, dark: context7Dark },
  figma: { light: figma },
  github: { light: github, dark: githubDark },
  linear: { light: linear, dark: linearDark },
  notion: { light: notion },
  playwright: { light: playwright },
  prettier: { light: prettier },
  ruff: { light: ruff },
  sentry: { light: sentry, dark: sentryDark },
  stripe: { light: stripe },
  typescript: { light: typescript },
};
