// The rules for commit messages and pull request titles (CONTRIBUTING.md, "Commits and pull requests"):
// Conventional Commits as commitlint's standard set has them, and nobody credited beside the author.
// scripts/commitlint.sh runs it.
import standard from "@commitlint/rules";

// Lines that agents, their tools and GitHub's merge button add by themselves.
const one = (...texts) => `(?:${texts.join("|")})`;
const DONE = one("assisted", "co-?authored", "created", "generated", "made", "written");
const AGENTS = one(
  ...["aider", "amp", "claude", "codex", "copilot", "crush", "cursor", "devin", "droid", "gemini", "jules", "opencode"],
);
const SESSIONS = one(
  ...["ampcode.com/threads", "app.devin.ai", "chatgpt.com", "claude.ai", "cursor.com/agents", "github.com/copilot"],
  "jules.google.com",
).replaceAll(".", "\\.");
const CREDITS = [
  `^${DONE}-(?:by|with):`,
  "^(?:agent-logs-url|amp-thread-id|claude-session):",
  // The name comes at once, so that "Made with the cursor at the end of a line" stays a sentence.
  `^\\W*${DONE} (?:by|using|with) \\W*(?:github |google |openai )?${AGENTS}\\b`,
  `https?://${SESSIONS}/\\S`,
].map((line) => new RegExp(line, "im"));

// What nobody words: the first commit of a repository, and what git and GitHub's button call a revert.
const FIXED = [/^Initial commit$/, /^(?:Revert|Reapply) ".*"(?: \(#\d+\))?$/];
// The same on a branch, from git and from Work, which keeps or skips a task's lesson. None of it lands on
// main, where a pull request is one commit.
const ON_A_BRANCH = [/^Merge /, /^(?:amend|fixup|squash)! /, /^Lessons: (?:keep|skip) a lesson$/];

// What the script checks: "title", "landed", or else the commits of a branch.
const checked = process.env.GLINT_COMMITLINT;
const given = checked ? FIXED : [...FIXED, ...ON_A_BRANCH];

/** The standard rules, which ask nothing of a subject that nobody worded. commitlint's own `ignores`
 *  would let the rest of such a message through too, credits included. */
const worded = Object.fromEntries(
  Object.entries(standard).map(([name, rule]) => [
    name,
    (message, ...how) => (given.some((subject) => subject.test(message.header)) ? [true] : rule(message, ...how)),
  ]),
);

export default {
  extends: ["@commitlint/config-conventional"],
  plugins: [
    {
      rules: {
        ...worded,
        // The parts have no notes of git's in them, and no diff, as an editor's file has.
        "no-credits": ({ header, body, footer }) => [
          !CREDITS.some((line) => line.test([header, body, footer].filter(Boolean).join("\n"))),
          "no co-author, no credit to an agent and no link to its session: take the line out",
        ],
      },
    },
  ],
  rules: {
    "no-credits": [2, "always"],
    // GitHub puts the pull request's number after a title that lands: " (#1234)".
    "header-max-length": [2, "always", checked === "title" ? 92 : 100],
    // Only a warning: nothing on GitHub looks at the body before it lands, and then it is too late.
    "body-max-line-length": [1, "always", 100],
    "footer-max-line-length": [1, "always", 100],
  },
  // The standard list would let "Merge the two dialogs into one" through as a title.
  defaultIgnores: false,
  helpUrl: "https://github.com/glinthq/glint/blob/main/CONTRIBUTING.md#commits-and-pull-requests",
};
