# Release notes

What changed in each version of Glint, newest first. Glint shows this file in its Release
Notes tab; how a section is written is in docs/RELEASING.md.

## 0.13.0 — 2027-01-01

- **Languages:** Open a file in a trusted folder, and Glint installs what it needs from Glint's own
  store: a language pack that colors it, or its language server. A notification names the extension.
  TypeScript, which Glint used to offer, now comes this way.
- **Languages:** Nothing is installed when the project or your PATH has the server already. An
  extension you remove does not come back by itself, and `glint.extensions.autoInstallLanguages`
  set to `false` stops all of it. The name and the text of your file stay on this computer.
- **Languages:** An extension can bring TextMate grammars, as in VS Code, for a language that Glint
  has no colors for. The first 30 packs, with LaTeX, Prisma, Gleam and Nushell among them, come to
  the store after this release.
- **Extensions:** An extension can edit the file it shows, with tools above the picture and keys of
  its own. Undo, Save and a change from outside work as in any file, and Glint asks you before an
  extension may do it. An Excalidraw that draws and edits comes to the store after this release.
- **Extensions:** In such a view ⌘+, ⌘− and ⌘0 (on Windows and Linux with Ctrl) zoom the drawing.
  The View menu still zooms the window.
- **Extensions:** In an extension's panel one press answers an agent's question: on a choice, on its
  number, or Enter for the answer the agent recommends. When the extension leaves time to take it
  back, the row has Undo until the answer goes. Rows open in place, and `?` lists the keys.
- **Notifications:** The list under the bell keeps the buttons, such as Install or Trust Folder,
  while they still have something to do. Opening the list used to take them away.
- **Security:** zbus 5.19.3 and 6.12.0 on Linux, past an advisory.

## 0.12.0 — 2026-12-31

- **Machines:** The computers that run agents have a page of their own: Show Machines in the
  palette, or Machines in the View menu. It shows each one's state, how many agents it runs at
  once and which accounts are signed in there. A new one gets a task only when you choose it,
  until you let Auto start tasks there.
- **Machines:** A PC is set up in one pass. Turn on Let Agents Use This PC there and type its six
  digits here. A list then says what is missing there: Git, the agent, its sign-in, access to the
  project. Install and Sign In mend most of it from here. The set-up sends no sign-in, key or
  token of this computer.
- **Machines:** Paired computers work only on the same version, so update Glint on both. A computer
  added over SSH takes neither new tasks nor chats: pair it by code.
- **Work:** New tasks run on a paired PC again; since 0.9.4 only old ones did. The agent there works
  on a copy of the task. Its steps, notes and documents come back, also what it did while this
  computer slept, and what you edit here reaches it.
- **Work:** Auto takes the machine with the smallest share of its agents busy, and New Task names
  it. The order in `glint.work.runOn` only settles a tie. Roles and Where in an open task are the
  same lists as in New Task.
- **Chats:** A new chat with Claude Code or Codex can work on a paired PC: pick it in the menu under
  the message field. It works there on a branch of its own, from what is pushed, and goes on while
  this computer sleeps. MCP servers and files that git ignores stay here. Review, Merge and Pull
  Request work from here, and the last two push the branch. So far only automated tests have tried
  it.
- **Chats:** In a wide panel a chat stands in one column in the middle, at most 720 px wide.
  `glint.agent.maxWidth` changes that, and `0` takes the whole panel, as before.
- **Agents:** The limits in the status bar take half the room: an agent's mark, the name of a
  profile you added, and the percent of its fullest limit. From 80% it names the limit, and once
  the limit is used up it says until when. A click shows that account's limits, a line each.
- **Agents:** In Agent Profiles a row has bars for the 5-hour limit and the fullest of the others.
  The switch "Switch here when another account runs out" replaces Pause and Resume.
- **Extensions:** An extension can show a file as a picture that follows the text as you type, and
  Open as Text goes back in the same tab. The first one, for Excalidraw drawings, comes to the
  store right after this release.
- **Extensions:** An extension can have a panel of its own, with an item in the status bar. Glint
  draws it, and asks you before the panel sees anything of your chats or tasks. The store has none
  yet.
- **Notifications:** A long message is easier to read: its icon and × stand at the first line, and
  its button goes under the words when they need the room.
- **Look:** The bright line of pixels under a chat's fade at some zooms is gone, and a switch that
  is on reaches the end of its track.

## 0.11.2 — 2026-12-30

- **Panels:** Work, Chats, Extensions, Structure, Search, Problems, Git and GitHub Actions share one
  look. Each begins with one row, the search or the branch with its buttons after it, and every
  group folds by a click, counts its rows and stays as you left it.
- **Panels:** Rows in Work, Chats and Extensions are one or two lines high, with their words on one
  vertical. An extension's author and version are in its tooltip and on its page.
- **Work:** The search is always there, and a task opens by a click on its mark.
- **Chats:** The panel has a New Chat button at the top.
- **Linters:** Findings of Biome 2.4 and newer are shown. Glint used to show none of them.
- **Extensions:** `@registry` now searches a full copy of the open MCP Registry, about 110,000
  servers.

## 0.11.1 — 2026-12-30

- **Chats:** The list no longer jumps while agents work. The main chat comes first, then Pinned,
  then Recents: open and past chats in one list, by when you last wrote in each. Pin a chat from
  its menu or drag it to Pinned, and drag pinned chats into the order you like.
- **Chats:** After a usage limit moves a chat to your next account, that account is no longer taken
  for used up. A fork stays on the account of the chat it came from.
- **Palette:** ⌘P (Ctrl+P) keeps its height while you type, and its rows change in one go. Enter
  waits for the new rows, so it never opens one of the last search. The search field has no box
  again.
- **Saving:** When the file's encoding lacks a character you typed, Glint offers to save as UTF-8.
  It used to write "?" in its place. A Save As that fails keeps the file's old name.
- **Git:** Revert on a new file asks, then removes it, and Revert on a deleted file brings it back.
  Pull merges when git has no setting of its own, and a clone that fails cleans up after itself.
- **Editor:** Fixes for the caret, the outline, brackets and comments, and
  `editor.occurrencesHighlight` takes the same values as in VS Code.
- **Keyboard:** Tab stays inside an open dialog, and Enter and Space press the button that has the
  keyboard. Imported keymaps and settings are read correctly.
- **Agents:** Usage limits are those of the account signed in now, on the machine the chat runs on.

## 0.11.0 — 2026-12-29

- **Look:** Glint has a new look: every button, field, menu, dialog, list and tooltip is drawn as in
  shadcn, from a kit of our own, in dark and light. Tooltips are light on a dark theme, and links
  are underlined.
- **Look:** Forms have a × that cancels. Enter on the No of one of Git's yes-or-no questions no
  longer says Yes.
- **Chats:** Messages, steps, blocks of code and attached files are drawn anew. An agent's
  questions come one at a time, and files stand in one row that scrolls.
- **Chats:** New Chat, Attach Files, Find in Chat and a chat's other commands work from the palette
  while you are in the editor. ⌘L (Ctrl+L) pressed again no longer adds the same selection twice.
- **Agents:** The menu shows the effort and fast mode the agent really runs with, and a pick is
  kept after another model and back. Fast mode that the agent has on by itself can be turned off.
- **Agents:** A chat with Cursor or an added agent stays in Plan when its MCP servers change, and
  a chat in Auto stays in Auto after a switch to an agent without it and back.
- **Agents:** When an agent does not take the renewed sign-in of an MCP server, the chat says so
  and offers Restart Chat. The review of a Docker server from the MCP Registry finds more ways to
  hand it your whole disk.
- **Extensions:** Glint's store shows how often an extension was installed and how people rate it.
  Sign in with GitHub to rate one or write a review, on its page under Reviews.
- **Fonts:** Russian beside a font without Cyrillic, such as Anthropic Sans, is in the system's own
  font, in the interface, the editor and the terminal.
- **Keyboard:** Keys no longer stop working after a tab closes, a panel hides or an item of the
  info bar is clicked. A chord of one view no longer runs its second key in another: ⌘K ⌘X could
  cut a file in the file list. With an island maximized, whatever you open or
  ask for comes in sight.
- **Palette:** Your recent actions are seen under the recent files without scrolling, and a key you
  took away in `keymap.json` is no longer shown.
- **Git:** ⌘↵ (Ctrl+Enter) in the commit message commits once. The second try said that the commit
  had failed, and an amend ran twice.
- **Images:** ⌘C (Ctrl+C) in the image viewer copies the picture.
- **Work:** New Task no longer says it filled the form when the agent could not, and a run of a
  recurring task keeps the link to its spec.
- **Work:** The arrows, Home, End, the page keys and Enter work in the Work list, and a card dropped
  above another stays there.
- **Window:** A window with no folder comes back with its side panels as you left them.
- **Agents:** Enter tries again when the list of agents could not be read.
- **Machines:** Pairing a PC again keeps the tasks placed on it.
- **Language servers:** A server you restarted no longer reports the failure of the one before it.
- **Linux:** A malformed message on the desktop's bus no longer stops Glint's notifications.

## 0.10.0 — 2026-12-27

- **Chats:** Every project has a main chat, the first row in Chats. Write to it what you need:
  it hands small work to other chats, makes tasks for large work, tells you what came of them
  and keeps the project's memory in `.glint/memory.md`. It runs on Claude Code or Codex
  (`glint.agents.mainChat`).
- **Chats:** Ask an agent to give a part of its work to other chats, of any agent and model:
  "have Codex review this". Each stands under the chat that started it, asks you for its own
  permissions, and its result comes back to that chat (`glint.agent.childChats`,
  `glint.agent.maxChildChats`).
- **Chats:** Ask a question beside a Claude Code or Codex chat, also while it works: `/btw`,
  `/side` or ⌘; (Ctrl+;). The answer comes in a panel over the field, and the chat stays as it
  was.
- **Chats:** A chat's goal (`/goal`) stays in sight above the message field, with how long it has
  been worked on and a button to clear it, the same for Claude Code and Codex.
- **Chats:** Skills such as `/implement` work with every agent and show in every chat's "/" list
  (`glint.agent.skills`).
- **Claude Code:** Ultracode in the model menu, and the workflows Claude Code runs, with their
  phases, agents and Stop. Changing the effort no longer restarts the agent.
- **Codex:** The pictures Codex makes show in the chat, Compact works, and `/review`, `/compact`
  and `/goal` are in the "/" list.
- **Security:** A picture from the web in an agent's reply, a tool's result or a language
  server's note is a link, and only a click opens it. Resting the pointer on a link shows its
  address. An SVG opens no other file or address.
- **Work:** A task can work in rounds until a command of yours passes: each round is a new chat
  that gets the command's output. It stops after 20 rounds, or 3 without progress.
- **Work:** When a step of a task fails, here or on a paired PC, a fixer agent gets the command,
  its output and the folder, and the step runs again (`glint.work.fixer`,
  `glint.work.fixerRounds`).
- **Work:** Picking a stage in any menu does what dragging the card does: Done on a task in
  review merges its branch first.
- **Work:** New projects keep their tasks in `.glint/tasks`, out of git. A project with tasks in
  `tasks/` offers to move them or keep them there.
- **Work:** A task moved to Done removes its worktree with the build folders and says how much
  space that freed, with Undo. Uncommitted files or loose commits keep it, and "Remove Done
  Worktrees" clears those that piled up (`glint.work.removeWorktree`). Removing a worktree no
  longer deletes a branch that was only pushed.
- **Cursor:** A message waits until the agent has taken the mode and model you picked. Cursor
  could answer on another model.
- **Machines:** The link to a paired PC no longer breaks on files of 64 KB or more, and Stop and
  Disconnect end every program with all that it started. An agent killed there no longer shows
  as running.
- **Machines:** Sending a task to a paired PC works when its folder for projects already is the
  project, and when the PC has never connected to GitHub over SSH. A folder with another
  repository is refused, and a refused SSH key says what to do.
- **Extensions:** A broken `.vsix` no longer makes Glint ask for gigabytes of memory.
- **Extensions:** An extension can bring code of its own (WebAssembly): commands, settings, edits
  of the open document. It runs only in a trusted folder, with the permissions it names. An
  extension updated beside another no longer leaves the list until a restart.
- **Settings:** On Windows, a settings file that another program holds for a moment is saved all
  the same.
- **Settings:** A `settings.json` or `keymap.json` that cannot be read keeps the last values and
  says so. Import from Zed turns a key off only where Zed's keymap does.
- **Fonts:** The interface can have a font of its own (`glint.ui.fontFamily`). It and
  `editor.fontFamily` take a list, and the first installed font is used.
- **Look:** Dialogs, menus and toasts are shadcn's components. Toasts lie in one stack at the top
  right that opens under the pointer, and every menu takes the arrows, Home, End and Esc.
- **Markdown:** A link by name (`[text][name]`) goes where the name says, and a few texts no
  longer break the preview or the search over past chats.
- **Editor:** Broken code no longer freezes the window while it is parsed or folded, languages
  inside a page keep their colors after an edit, and a restarted language server keeps its
  problems.
- **Git:** Stage Hunk works for a new file, the selection stays when Space stages a file, and the
  buttons of the blame card take a click.
- **Terminal:** Resting the mouse on a path at the right edge no longer crashes Glint.
- **Release:** Glint comes with its licence and the licences of what it includes.

## 0.9.6 — 2026-12-22

- **Work:** Take your issues from YouTrack: connect with the server's address and a permanent
  token, then pick them in Take from YouTrack…, or paste an issue's link into New Task. The
  task gets the issue's text, comments and files.
- **Work:** A task shows when its issue changed in YouTrack; Update brings the new copy and
  leaves what you wrote. Glint only reads, it sends nothing to YouTrack.

## 0.9.5 — 2026-12-22

- **Agents:** Claude's models come from Claude Code itself, so a new one shows without a new
  Glint. Opus 5.6 is first (needs Claude Code 2.1.354 or later).
- **Agents:** Fast mode is offered only on models that have it.
- **Agents:** Quitting, Restart to Update and closing the last window ask first while agents
  work (`glint.agent.confirmQuit`).
- **Palette:** Every "+", in the editor, the panels and the terminal, opens the All tab. The
  shells stay under the caret beside the terminal's "+".
- **Security:** wasmtime 51.0.2, past three advisories.

## 0.9.4 — 2026-12-18

- **Work:** A task's whole state lives in its `task.json`, outside git. Agents change it only
  through `Glint task …`, and Glint never moves a stage by itself.
- **Files:** The tree hides nothing: `.git`, excluded files and dotfiles show dimmed
  (`explorer.showExcluded`).
- **Panels:** Tabs show their names again; Show Icon Only in a tab's menu. Islands' shadows
  and rounded corners show whole.
- **Crashes:** A crash leaves a report, and the next start offers to open it or report it.
- **Agents:** Profiles in the agent menu line up under their agent.

## 0.9.3 — 2026-12-17

- **Work:** Send a task to a paired PC, or let Auto pick one by load. The agent keeps running
  while the Mac sleeps. Machine filter on the board, a count per machine in the status bar.
- **Work:** An open task starts with what to do next, its activity and its plan's steps.
- **Work:** A task keeps its chats when renumbered; closing a runner chat's tab no longer
  restarts the task.
- **Files:** Cut, copy and paste files and folders (⌘X, ⌘C, ⌘V).
- **Release:** The Linux debug symbols are complete again.

## 0.9.2 — 2026-12-17

- **Work:** The board shows whose turn each task is: one chip says whether it waits for you,
  which agent works on it and for how long, or why it is queued. A "Waiting for you" filter and
  "Agents N / M" in the header, each column's agent in its header, and Done folds into a strip.
  The List groups tasks the same way.
- **Git:** History stays smooth on big repositories: it reads the log once and pages through
  it, and reads a commit only when its card opens.
- **Agents:** Long chats stay smooth while an agent streams.
- **Agents:** A click on an account in the usage bar shows that account; any profile can be
  renamed; a new chat starts in the mode picked last.
- **Machines:** A PC finds Claude Code and Codex where the agent panel finds them, also
  outside PATH.
- **Files:** Every click on a folder opens or closes it.
- **Performance:** Glint: Record Performance (`glint.perf.record`) writes every slow frame for
  60 s to a log, with what rendered, programs started and long main-thread tasks. Each release
  keeps its debug symbols beside it.
- **Release:** Glint no longer ships GPUI's test support, and the app is smaller.

## 0.9.0 — 2026-12-17

- **Machines:** Pair a PC by a six-digit code instead of setting up SSH: Let Agents Use This
  PC on the PC, Connect by Code on the Mac. The code never travels, and the two keep each
  other's keys. Add Machine also picks a host from `~/.ssh/config`.
- **Agents:** When a usage limit runs out, the chat goes on with the next profile of the same
  agent, conversation and all (`glint.agent.switchOnLimit`). Profiles can be paused.
- **Agents:** The limits of every signed-in Claude Code and Codex account at the left of the
  status bar; a click opens the usage popover with Agent Profiles… and Refresh
  (`workbench.statusBar.usage`).
- **Connectors:** Glint signs in to a remote MCP server once, for every agent and profile,
  keeps the token in the system keychain and renews it before it expires.
- **Work:** Scheduled tasks: a task with `every:` makes a run on its schedule, and an
  optional `gate:` script decides whether there is work. Make Recurring… in a task's menu.
- **Work:** A task shows when its agent has finished, with To Review and Done right on the
  card, row, panel and chat. Work reads the settings of the folder it shows, also with
  several windows open.
- **Window:** A window stays on its own folder, as in VS Code: a chat or tab of another
  project no longer switches its title, Files, Git, Work or ⌘P.
- **Palette:** An All tab, first and the default on ⌘P.
- **Fixes:** Esc closes every modal and popup. One width for tooltips, one spinner for every
  loader, icon-only tabs keep their width, pictures pasted into New Task become attachments,
  and a task's plan chat no longer vanishes from Work.

## 0.8.0 — 2026-12-16

- **Connectors:** MCP servers in Glint's store: GitHub, Linear, Sentry and others install in
  one click from the Extensions view (`@mcp`) or Browse Connectors… in MCP Servers, with a
  form for their settings and sign-in.
- **Connectors:** Thousands of servers from the open MCP Registry under `@registry`. They are
  not reviewed by the team, so each install shows what it runs before you confirm.
- **Work:** Three roles per task, plan, build and review, each its own agent, with project
  defaults. After every build a reviewer chat with its own context checks the work, fixes
  what it can and sends the rest back; merging stays yours.
- **Work:** New Task from plain text: an agent fills in the form and you press Create. Make
  Task from Chat goes through the same form. A click on a task opens its panel.
- **Work:** One lessons file per project, which every task agent reads first and the
  reviewer adds to (`glint.work.lessons`).
- **Agents:** Profiles: several accounts of Claude Code or Codex side by side, each signed in
  on its own, with its own usage limits and past chats, picked wherever an agent is picked
  (`glint.agent.profiles`).
- **Agents:** Task chats can run on another machine over SSH, such as an idle PC, in the
  task's worktree there; the branch comes back through the project's remote
  (`glint.machines`, `glint.work.runOn`).
- **Fixes:** A tab's menu no longer stops the app while it asks git about the file. Tabs
  shrink when there are many. Placeholders are translated.

## 0.7.6 — 2026-12-16

- **Window:** One kind of window. The Agents window is gone: every window has a Chats tool
  beside Files and Git, and the tools and Work follow the tab in front. An Agents window that
  was open at the last quit comes back once as a window with no folder, with its tabs.
- **Agents:** Write while the agent works: a message waits in a queue, or steers the turn
  that runs where the agent can take it (`glint.agent.followUp`).
- **Agents:** Continue a chat in another agent (`/continue`, or the agent's name in the chat
  opens a menu). The new agent gets the thread within its budget and the whole of it in a file.
- **Agents:** Follow the agent: the button under the field opens each file the agent reads
  or edits; your own move stops it.
- **Agents:** Terminal chats: an agent's own CLI, or a shell, as a chat in the list, with its
  title and state from the terminal (`glint.agent.terminalCommands`).
- **Agents:** How much of your plan's limits is used: a ring and its percent beside a Claude
  Code or Codex chat's model menu, and a card when a limit is reached
  (`glint.agent.usageLimits`).
- **Agents:** The computer stays awake while an agent works (`glint.agent.preventSleep`).
- **Git:** The agent writes the commit message: the sparkle in the message field, and in a
  worktree chat's Merge and Pull Request cards. Claude Code, Codex, Cursor, any added agent or
  your own command can write it (`glint.git.messageAgent`).
- **Git:** Blame in the editor: who changed the line with the caret, at its end and in the
  info bar, with VS Code's `git.blame.*` keys and commands.
- **Git:** A file's history in the Git tool, renames followed; a click opens that commit's
  diff of the file.
- **Editor:** Errors and warnings at the end of their line, with a faint tint on the row, and
  Error Lens's `errorLens.*` keys so your VS Code settings carry over.
- **Fixes:** Release Notes open from every window again. Taking a task works on Windows, where
  git turns `task.md` into CRLF.
- **Inside:** GPUI 0.3.16 and gpui-kit 0.13; lints for GPUI mistakes; tests through
  cargo-nextest; seeded random tests (one found a stale "needs you" after Allow, now fixed);
  speed measured by `#[perf]` tests apart from the test run.

## 0.7.5 — 2026-12-15

- **Work:** Tasks live as folders in the repository (`tasks/NNN-slug/` with a `task.md`). The
  Work tool lists them beside Files and Git, the Task panel shows the task of the tab in
  front, and a board moves them through Inbox, Plan, In Progress, Review and Done.
- **Work:** Agents take tasks by themselves when their stage allows: a queue with a limit on
  agents at once, and two gates that stay yours, approving the plan and merging.
- **Agents:** Find in a chat (⌘F) and search past chats by what they say, not only by title.
- **Agents:** A sound and a Dock badge for chats that wait for you or finish out of sight.
- **Agents:** Find Issues: the agent reviews the changes and its findings sit at their lines.
- **Agents:** Edit a message, rewind a chat to it, or fork the chat from there.
- **Agents:** A new worktree runs the project's setup commands before the agent starts.
- **Agents:** Send one request to several agents and compare their runs side by side.
- **Agents:** A command run from the Agents window shows its page or dialog there, instead of
  opening a project window.
- **UI:** Buttons, chips, dialogs and key labels come from the shared component kit, with one
  size and look everywhere.

### Work

A task is a folder: `task.md` holds its title, stage and other keys in front matter, and its
Decisions, Pain points and Open questions; anything else in the folder is the task's
artifacts. Numbers are counted over every branch and worktree, so two tasks never get the same
one. New Task (palette or "+") makes a task; Make Task from Chat turns a chat into one. Drag a
card on the board, or use ⌥→ and ⌥← (Alt+Right and Alt+Left on Windows and Linux), to move it
to the next or previous stage.

With Autostart on, a task in Plan gets an agent that writes a plan in the task's own worktree;
you approve it (or drag the card to In Progress), and a build agent takes it from there. At
Review the task's pull request opens; merging it moves the task to Done. `glint.work.maxAgents`
(2 by default) limits how many run at once, and a task waits while another one owns the same
files. Agents start only while Glint is open.

## 0.7.4 — 2026-12-12

- **Agents:** Preview: a chat runs its project's dev servers from Claude Code's
  `.claude/launch.json` in terminal tabs, shows each one as a chip, and opens it in the
  browser once it answers.
- **Agents:** A worktree chat's pull request shows its checks. Fix CI hands the failures to the
  agent, Auto-Fix CI does it by itself, and Glint merges the pull request when its checks pass.
- **Agents:** Cursor's command-line agent is now called Grok Build. Glint finds it as before,
  and on Windows where Grok Build installs it.
- **Review:** Comment on changed lines in a diff and send the comments to the agent's chat in
  one message.
- **MCP:** The MCP Servers window lists every server with its status, sign-in and tools. A chat
  turns servers on and off for itself, and a project's own `.mcp.json` servers start once you
  allow them.

### Preview

The globe at the right end of a chat's message field lists the configurations of
`.claude/launch.json`, the file Claude's desktop app writes and reads; one click starts one.
It runs in a terminal tab of its own in the bottom panel, in the chat's folder (a worktree
chat's worktree), with `PORT` set, and moves to the next free port when its own is taken. A
chip above the field shows it starting, ready, not answering or failed; its menu has Open in
Browser, Show Log, Copy URL, Restart and Stop. Stop, closing the tab and Ctrl+C in the tab end
the server with what it started, and Remove Worktree stops a worktree's servers first. With no
file, Set Up Preview asks the chat's agent to write one. Servers run only in a folder you
trust. `glint.preview.openBrowser: "never"` keeps the browser closed.

### Pull request checks

After "#42" on a worktree chat's chip, an icon shows the checks of the pull request's newest
commit; a click opens them on GitHub. While checks fail, Fix CI sends the agent the failed
checks with the end of their logs. Auto-Fix CI, in the chip's menu, does that by itself, then
commits and pushes the fix, up to three times in a row. Merge #42 When Ready… picks the merge
method; Glint then merges the pull request through GitHub once its checks pass, while Glint is
open. In the Agents window the bar after "#42" shows the checks, and the chat's row menu has
Fix CI, Auto-Fix CI and Merge When Ready….

### Comments on changed lines

In a Changes tab, or the Git tool's diff of unstaged changes, the + beside a line of the inline
layout opens a comment box; Shift-click or drag takes a range. The bar above the diff counts
the comments and sends them to the chat at once (⌘↵, Ctrl+Enter on Windows and Linux): one
message with each comment's file, lines and quoted text. `glint.review.send: "field"` puts the
message into the chat's field instead. Comments follow their lines as the file changes and stay
until you send or discard them.

### MCP servers

MCP: Show Servers in the command palette, or Manage MCP Servers… in a chat, opens the MCP
Servers window: each server with where it comes from, its status in the open chats, switches
for it and its tools, Sign In, Use a Token… and Remove. Add Server… takes a local or a remote
server, or pasted JSON, and keeps secrets in the system keychain; Import… copies servers from
Claude Code, Claude Desktop, Cursor, Codex and VS Code. In a chat, + → MCP Servers turns a
server on or off for that chat. In a trusted folder a card asks before a project's
`.mcp.json` servers start ("This project adds 2 MCP servers"); MCP: Reset Project Server
Choices forgets the answers.

## 0.7.3 — 2026-12-11

- **Git:** Clone Repository works. The welcome page's Clone Repository…, Files' Clone from
  Git… and Git: Clone in the command palette ask for a URL and a folder, clone with progress
  and Cancel, and open the clone.
- **Agents:** MCP servers listed in the `glint.mcp.servers` setting reach every chat: Claude
  Code, Codex and ACP agents.
- **Files:** On macOS the Open panel (⌘O, Open Folder…) comes up faster.

### Clone Repository

Paste a repository's URL, then pick where it goes. Glint remembers the folder you chose last;
`git.defaultCloneDirectory` sets one for good. A notification shows git's progress
("Receiving objects 45%") with a Cancel button. A user name, password or host key that the
server asks for is asked in Glint, as for a push. A clone that fails or is cancelled leaves no
folder behind.

### MCP servers

`glint.mcp.servers` in the user settings takes the shape of `.mcp.json` and Claude Desktop's
file. Glint hands the list to each agent in the form that agent reads. The window that lists
the servers, with their statuses and sign-in, comes in a later version; until then a
project's own `.mcp.json` is not started in Claude Code chats.

## 0.7.2 — 2026-12-09

- **Agents:** A bottom panel under the chats holds the Terminal, as in a project window. ⌘J
  (Ctrl+J on Windows and Linux), View → Bottom Panel and a title-bar button show and hide it.
- **Agents:** The Agents window's title bar is a project window's: the panel toggles, Tools and
  the robot on the left; ⚡, Search, the bell and the gear on the right. ⌘B and ⌥⌘B show and
  hide the side panels here too.
- **Agents:** What the Agents window tells you comes as a toast at the top right and stays in
  the bell's list, as in a project window.
- **Agents:** Fixed: a side panel closed with no tab in it could not be opened again; it now
  comes back with its tools.
- **Agents:** Fixed: closing a chat by its row's × while a file opened from it was in front
  brought the chat straight back.
- **Agents:** Esc closes an open menu or a rename before it hides the toasts.

### The bottom panel

The Terminal of the selected chat now lives in a bottom panel under the middle column, closed
at first. ⌘J opens it with the keyboard in the Terminal and closes it again; its height and
tabs come back with the window. A layout kept by 0.7.0 or 0.7.1 moves its Terminal down once.

### The title bar

On the left are the left, bottom and right panel toggles, then the Tools grid, which lists
Chats, Changes, Files, Terminal, Git, Search, Problems and Structure and brings the one you pick
to the front, and the robot, which takes you back to the chat's project window. On the right
are ⚡ with the project's language servers, linters and formatter, Search, the bell with its
notifications, and the gear.

## 0.7.1 — 2026-12-05

- **Extensions:** ⇧⌘X (Ctrl+Shift+X on Windows and Linux) opens an Extensions panel with one
  search, as VS Code's: installed extensions, Glint's store and Open VSX in one list, with
  filters such as `@installed` and `@updates`.
- **Extensions:** Each extension opens a page of its own, with its details, README and
  Changelog. The panel's tab counts the updates that wait.
- **Extensions:** Fixed: a setting changing while the Extensions window was open moved the
  selection to the first row, so ↵ or ⌘↵ could act on another extension.
- **Extensions:** Fixed: an extension you had just uninstalled still showed as installed.
- **Extensions:** Fixed: on Windows and Linux the key hint to uninstall an extension from
  another editor named the Windows key; it is Ctrl+Enter.

### The Extensions panel

With the search empty it lists **Installed**, **Glint Store** and **Popular Themes on Open
VSX**; typing searches all three. Type `@` for the filters, or use **Filter Extensions** in
the panel's header: `@installed`, `@enabled`, `@disabled`, `@updates`, `@popular`,
`@category:themes` and the other categories, `@store` for Glint's store and `@openvsx` for
Open VSX alone. A row's button installs or updates, and its gear has the rest.

Click an extension to see its page; double-click or ↵ keeps the tab. README and Changelog come
from the installed extension, or from Open VSX when you open the page. The Extensions window
shows the same list, and there ↵ still does what the row's button says.

Opening the panel asks Glint's store and open-vsx.org, at most once an hour, and what you type
is searched on open-vsx.org. A page of an extension from Open VSX loads its README and images
from the addresses it names. `glint.extensions.countBadge` turns the count off.

## 0.7.0 — 2026-12-04

- **Agents:** The Agents window (⇧⌘A; Ctrl+Shift+A on Windows) shows every project's chats in
  one window, by state: needs you, working, unseen. Its columns are panels like a project
  window's, with tabs you can split and drag.
- **Agents:** Files and diffs open as tabs in the Agents window, as real editors: you save,
  format, go to definition, search the folder and preview Markdown without leaving it.
- **Agents:** A chat shows in its project's window and in the Agents window at once, one chat
  with one agent behind it, and a file open in both is one document.
- **Agents:** A system notification when a chat waits for you or finishes while you cannot see
  it (`glint.agents.notifications`).
- **Agents:** A long message you sent collapses, with Show more.
- **Extensions:** The extension store opens: the Glint tab of the Extensions window lists
  Glint's extensions, installs one with ↵, and keeps them up to date.
- **Extensions:** Prettier, Biome and Ruff are extensions from the store, and the Tools tab is
  part of the Glint tab. An extension can bring its own formatter.
- **Extensions:** The Open VSX tab shows what it knew at once and refreshes behind it.
- **TypeScript:** Opening a TypeScript or JavaScript file with no language server offers to
  install the TypeScript extension. One click gives completion, problems, go to definition
  and ⌘-click on a component, with TypeScript 7.
- **Agents:** In a folder you have not trusted, Claude Code runs none of the folder's own
  hooks, settings or MCP servers, and your own setup keeps working.
- **Agents:** Gemini CLI, OpenCode, GitHub Copilot, Cursor's agent and other added agents start
  only in a trusted folder, with Trust Folder in the chat.
- **Agents:** A chat in a window with no folder runs in your home folder and finds your tools,
  and a chat's worktree is trusted as its project is.
- **Editor:** Opening a file no longer shows the text of another open file that was deleted or
  saved over by another program.
- **Linux:** A program Glint has just written no longer fails to start with "Text file busy".

### The Agents window

⇧⌘A, the **Agents** button in a project window's title bar, or File → Open Agents Window opens
it; on Linux it has no key yet. On its left are the chats of every project you have open or
opened lately: first the ones that need you, then those working, then those finished since you
last looked, then the rest, and below them past chats by day. **New Chat** asks which project
the chat runs in. Chats open as tabs in the middle, the same chat as its tab in the project's
window; on the right are the active chat's Changes, Files and Terminal, and "+" adds Git,
Search, Problems and Structure. Every column works as a project window's panels do: tabs, ⌘W,
tabs by number, splits and dragging between them, and the layout comes back with the window.

A chat here has no header. Right-click it in the list (or "…") to rename it or move it to the
Trash; a worktree chat's menu also opens its worktree in a new window, reveals it, copies its
path or removes it. Merge and pull requests are in Changes.

A file or diff opened from a chat, Changes, Files, Git or Search opens as a tab here, with the
language server, linters and formatters of its folder, and only as far as you trust the folder.
⌘P and ⇧⌘F search the active chat's folder, ⇧⌘P acts on its project, and ⇧⌘A goes back to the
chat's project window. The window opens only when you ask for it, and after a restart it comes
back only if it was open.

A notification names the agent and the chat ("Claude Code needs you · Fix the login form",
"Codex finished · Add tests", or "… stopped: <reason>" when a turn fails), and a click selects
that chat. `glint.agents.notifications` is `whenHidden` by default, or `off` or `always`.

### The extension store

Extensions › **Glint** lists what the store has, with search and, for the selected one, what
it gives and what it may do, in sentences Glint writes from its manifest, in your language.
↵ installs it: Glint checks the archive and every download against the checksums the store
signed. Glint looks for updates once a day while an extension from the store is installed
(`extensions.autoCheckUpdates`). An update that asks for nothing new installs by itself
(`extensions.autoUpdate`); one that asks for more waits for you to Review it. The store's list
is signed with a key of its own, and Glint refuses one it did not sign.

The store holds four extensions: TypeScript and JavaScript (your project's own TypeScript 7
when it has one, else a copy Glint downloads from npm), Prettier, Biome and Ruff. Tools you
installed in an earlier Glint become these extensions and keep working offline. The commands
that installed tools now open or act on them. A formatter or tool you turned off says so and
offers Enable, which then formats the file.

### Agents in an untrusted folder

A folder you have not trusted still runs no git hooks, and now no agent runs its code either:
- Claude Code starts with only your own settings, so the folder's `.claude/settings.json`
  hooks, `env` and `apiKeyHelper` and its `.mcp.json` servers stay off. Your own hooks, MCP
  servers, skills and workflows keep working.
- Agents that would run the folder's hooks or servers wait for Trust Folder, and what you sent
  meanwhile goes in order once you trust it.
- Codex keeps its own rules for folders it has not trusted.

## 0.6.1 — 2026-12-01

- **Git:** Hooks that run `npm`, `node` or other tools you installed, such as husky's
  pre-commit and pre-push, work when Glint is opened from the Dock or Finder.
- **Agents:** Claude Code, Codex and added agents, their sign-in and their past chats find
  `node`, `npx` and your other tools the same way.
- **Changes:** The pull request of your branch shows when `gh` comes from Homebrew.
- **Menus:** A submenu, such as the agent's Effort, opens on the side where it fits from its
  first frame, instead of opening on the left and then jumping to the right.
- **Extensions:** The Extensions window has a Glint tab for the coming extension store. The
  store is not open yet, and the tab says so.

### Your PATH

An app opened from the Dock or Finder gets a bare `PATH`, without Homebrew, nvm or your other
tools. Glint now asks your login shell for its `PATH` once, in the background, and in a trusted
folder gives it to git and to the agents' CLIs. Their hooks, `npm`, `npx` and `gh` are then the
ones your terminal finds, as in VS Code. The window never waits for the shell. A folder you
have not trusted still runs no git hooks, and its programs keep Glint's own `PATH`.

## 0.6.0 — 2026-12-01

- **Worktrees:** Open a pull request from a worktree chat: Glint commits, pushes the branch
  and opens the pull request on GitHub, with a title and a description the agent writes.
- **Worktrees:** The chat's branch chip shows its pull request's state, and Push to #42
  sends later work to it.
- **Editor:** ⌘-click opens the file an import, a CSS or HTML path or a Markdown link
  names, and a web address in the browser; no language server needed.
- **Editor:** A completion row shows one line of a long detail; the documentation pane
  shows the rest.
- **Extensions:** Glint's own extensions: language servers and the programs they download,
  color themes, file icon themes and snippets, installed from a folder.
- **Extensions:** Turn an extension off for every project or for one; each window follows
  its own project.
- **Files:** What git ignores (`.env`, `node_modules`) is listed in the tree, dimmed, as
  in VS Code; `explorer.excludeGitIgnore` hides it.
- **Agents:** The buttons under the chat's field share one height and one middle line.
- **Agents:** A chat no longer offers Sign In again right after you signed in.
- **Syntax:** Code nested in templates (a tagged template in JavaScript, a heredoc in PHP)
  keeps its highlighting after an edit.
- **Syntax:** Two `.properties` or dotenv files parsed at once no longer hang Glint.

### Pull requests

**Pull Request** sits after Merge in a worktree chat's changes bar, in its branch chip's
menu, in the Changes tab's header and in ⇧⌘P ("Agent: Open Pull Request…"). Its card asks
the chat's agent for a title and a description, following the repository's
`.github/pull_request_template.md` when it has one; you can edit both and mark the pull
request a draft (`glint.agent.pullRequestDraft`). Create Pull Request commits what is not
committed yet, pushes the branch with git's own credentials and opens the pull request
with the GitHub sign-in the GitHub Actions tool uses: the GitHub CLI's token or a token you
paste. The chip then says "#42 Open", Draft, Merged or Closed, and once the pull request is
merged the bar offers Remove Worktree….

### Links in code

Hold ⌘ (Ctrl off macOS) over a path and it turns into a link; a click opens its file. Links
are the imports of TypeScript and JavaScript (also in Vue and Svelte), CSS `@import`,
`@use` and `url()`, HTML `src` and `href`, and Markdown links and images. An import
resolves as TypeScript resolves it, with the `paths` of `tsconfig.json` or
`jsconfig.json` and the packages in `node_modules`, so links work without a server and in
a folder you have not trusted. Over a symbol, ⌘-click is still the server's go to
definition. A path that names no file says "Cannot find". Open Link in ⇧⌘P follows the
link at the caret, and `editor.links` turns Glint's links off.

### Glint extensions

A Glint extension is a folder with a `glint-extension.json`: language servers and the
programs they download, checked against their checksums, color themes, file icon themes
and snippets, all as data. "Install Extension from Location…" in ⇧⌘P links such a folder;
running it again after an edit reads it again and restarts its servers. Extensions ›
Installed lists them under Glint Extensions, with what each may do in words Glint writes
from its manifest. An extension turned off in a project's settings
(`glint.extensions.disabled` in `.glint/settings.json`) gives nothing in that project's
window, neither servers nor themes nor snippets, and keeps working in other windows. The
store comes in a later version.

### Git-ignored files

Files lists `.env`, `node_modules`, `target` and the rest of what git ignores, dimmed, as
VS Code does. `explorer.excludeGitIgnore` hides them again, and changing it or
`files.exclude` re-filters the open tree at once; a folder's own `.glint/settings.json`
counts from the moment it opens. Go to File and Find in Files still leave ignored files
out, and a build writing into `target/` does not make Glint run git status. Following the
file in front opens ignored folders too, so going to a definition in `node_modules` shows
it in the tree.

## 0.5.0 — 2026-11-30

- **Formatting:** Format Document (⇧⌥F) and Format Selection with the project's Prettier or
  the file's language server, and format on save (`editor.formatOnSave`).
- **Formatting:** Glint installs Prettier, Biome and Ruff when you ask, from the Tools tab of
  the Extensions window.
- **Linters:** ESLint quick fixes at ⌘.: fix the problem, fix all of a rule in the file,
  disable a rule for the line or the file, open the rule's documentation.
- **Problems:** TypeScript errors in the hover are readable: the chain indented, the types
  as highlighted code, the error's code a link to its explanation.
- **Editor:** The tag that matches the one under the caret is boxed in HTML, JSX and other
  tag languages, and renaming one renames the other (`editor.linkedEditing`).
- **GitHub Actions:** Workflows, runs, jobs and their logs in a tool of their own, and the
  run of your branch as a dot in the title bar.
- **GitHub Actions:** Re-run a run or its failed jobs, cancel one, and start a workflow with
  Run Workflow….
- **Interface:** The command palette and every menu in Russian, from the system's language
  or the `locale` setting; a command is found by its Russian or its English name.
- **Panels:** Narrow panels stay readable, and agents are drawn in their brands' colours.
- **Editor:** One undo removes a whole input-method composition, however long you took to
  pick it.
- **Terminal:** The last lines a program prints before it exits are no longer lost.

### Russian

With `"locale": "ru"`, or `"auto"` (the default) on a system in Russian, ⇧⌘P and the menus
(the app menu, ☰, the gear, context menus and the panels' button menus) are in Russian.
The palette shows a command's Russian title with its English one beside it, and finds it by
either; "е" and "ё" match each other. The language changes without a restart: ⇧⌘P
"Configure Display Language". Notifications, the status bar, dialogs, settings and the agent
chat are still in English; they come in later stages.

### Formatting

⇧⌥F formats the file with the formatter `editor.defaultFormatter` names, or else with the
project's own Prettier (`node_modules/.bin/prettier`), or else with the file's language
server. A folder you have not trusted never runs its Prettier. Format on save formats
before writing and says once when the formatter it should use cannot run.

Extensions › **Tools** installs Prettier, Biome and Ruff into Glint's own folder, checked
against their published checksums. Glint uses its own copy only where the project expects
the tool and has none: the project configures it, or `editor.defaultFormatter` names it.
Biome and Ruff format only where `editor.defaultFormatter` names them, as in VS Code. When a
tool is missing, the notification has an Install button.

### ESLint and TypeScript

⌘. on an ESLint problem lists ESLint's own fix and suggestions, Fix all, the two disable
comments and the rule's documentation, next to the language server's actions. TypeScript's
long errors keep their chain's indentation and show types in TypeScript's colors;
`glint.typescript.readableErrors` turns this off.

### Matching tags

With the caret in a tag's name, both names are linked: typing changes the other one too,
and Escape before the first letter unlinks them, so you can rename one side only. The
linked names are tinted; `highlight-matching-tag.enabled` turns the box off.

### GitHub Actions

The GitHub Actions tool (in the left island) lists the workflows of the repository's
GitHub remote, their runs, jobs, steps and logs. Glint signs in with the GitHub CLI's token
when `gh` is there, or with a fine-grained token you paste, kept in the system keychain.
Re-run, Re-run Failed Jobs and Cancel Run are in a run's context menu, and Cancel asks
first; Run Workflow… (▶ on a workflow's row, or ⇧⌘P) asks for the branch and the
workflow's inputs. Writing needs a token that may write Actions; Glint says
so when yours can only read.

## 0.4.2 — 2026-11-29

- **Agents:** Any agent from the ACP registry in the agent chat: GitHub Copilot, Gemini CLI,
  OpenCode and about forty others, added in one step.
- **Agents:** Your own ACP agent from `glint.agent.servers`, in the shape Zed uses.
- **Agents:** Sign in the agent's own way or in Glint's terminal; its modes, models and effort
  in its own words.
- **Agents:** Past Chats, and chats after a restart, for every agent that keeps its sessions.
- **Worktrees:** An agent chat can work on its own branch in a copy of the project, so several
  agents work at once without touching each other's files.
- **Worktrees:** Review a chat's changes, merge them into your branch, settle a conflict in the
  chat, and remove the worktree.

### Agents

"Agent: Add Agent…" in ⇧⌘P opens the ACP registry: pick an agent and press ↵. Glint writes it
into your user settings and opens a chat with it. "Agent: Show Agents" lists the agents you
have; ↵ opens a chat, ⌘↵ removes an added one.

- An agent published as an `npx` or `uvx` package runs through your own Node.js or uv. An
  agent published as a build is downloaded by Glint once you say so, checked against the
  registry's SHA-256 and kept in Glint's own folder.
- When something an agent needs is missing (Node.js, uv, its program, a build for this
  system), the chat says what, with a way to get it.
- An agent that is not in the registry, or your own build of one, goes into
  `glint.agent.servers` in the user settings: a `command`, its `args` and `env`.
- Every agent shows the same way everywhere: a blank chat's cards, "Agent: <name>" in ⇧⌘P,
  the Agents picker and Past Chats.
- Claude Code, Codex and Cursor work as before.

### Worktrees

Under the chat's field, after the model menu, **Local** or **Worktree** says where a new chat
works. With Worktree, the first message makes a git worktree on a branch of its own
(`glint/<words of the message>`, from the project's `HEAD`) and the agent works there; Glint
remembers the pick for the next chat. "Agent: New Chat in a Worktree" in ⇧⌘P opens one directly.

- The chat's tab shows the branch icon, and its header the branch. A bar above the field says
  what changed in the worktree, with Review and Merge.
- **Merge into main…** commits what is left uncommitted (the message starts as the chat's
  title) and merges the branch into the project's. It says first what stands in the way: a turn still
  running, the project on another branch, or changes of yours in the same files.
- A conflict offers **Resolve in Chat**, which asks the agent to merge main into its branch and
  settle it there, or **Merge Anyway**, which leaves git's conflict markers in the project.
- **Remove Worktree…** in the branch menu removes the folder, and the branch once it is merged.
  When uncommitted changes or unmerged commits are there, it says which before it goes.
- Past Chats lists the chats of the project and of each of its worktrees, and a worktree chat
  comes back in its worktree after a restart.
- `glint.agent.worktreeFolder` (default `.glint/worktrees`, kept out of git status) and
  `glint.agent.worktreeBranchPrefix` (default `glint/`) choose where they go. A worktree needs
  git 2.38 or newer for the conflict check.

## 0.4.1 — 2026-11-26

- **Updates:** Updates are signed with a new release key. Install this version: later ones carry
  only the new key's signature, and an older Glint cannot accept them.

## 0.4.0 — 2026-11-26

- **Markdown preview:** ⇧⌘V shows a Markdown file rendered, ⌘K V beside its editor, as you type.
- **Markdown preview:** The preview and the editor scroll together; a double-click goes to that line.
- **Markdown preview:** Links to other Markdown files open in the preview; `https` images load.
- **Release notes:** A tab with what changed in each version, opened once after an update.
- **Release notes:** The version at the right of the status bar; a click opens the notes.

### Markdown preview

Open a `.md` file and press ⇧⌘V to see it rendered in a tab beside it, or ⌘K V to see it in
the island on the right while you type in the editor. The book icon at the right of the tab
row and the editor's context menu do the same.

- The preview follows the Markdown file you edit last. "Markdown: Toggle Preview Locking"
  keeps one on its file.
- The preview and the editor scroll together, and the block the caret is in is marked. A
  double-click in the preview puts the caret on that line.
- Code blocks are highlighted and have a copy button; tables, task lists and GitHub's
  alerts (`> [!NOTE]`) are drawn as on GitHub.
- A link to another Markdown file opens it in the preview, `#heading` links scroll to the
  heading, and other files open in Glint.
- The `markdown.preview.*` settings are VS Code's.

### Release notes

After Glint updates itself, the Release Notes tab opens on the new version: what changed,
area by area, and the detail under it. Earlier versions are listed on the left. The
version at the right of the status bar opens it at any time;
`workbench.statusBar.version` hides it.

## 0.3.0 — 2026-11-25

- **Language servers:** Problems, completion, hover and go to definition from the project's language servers.
- **Language servers:** Find references, and rename a symbol across files.
- **Language servers:** Quick fixes, from the server's code actions.
- **Snippets:** VS Code snippets with tabstops, from extensions and your own.
- **Extensions:** VS Code color themes and file icon themes.
- **Changes:** A branch compared with the one it left, in a tool tab.
- **Changes:** A menu on each file, as in the Claude Code app.
- **Git:** A `…` menu beside Refresh, with the commands it needs.
- **Git:** Passphrases and passwords are asked in Glint.
- **Diff:** Long lines scroll sideways.
- **Editor:** A context menu on right click.
- **Agent chat:** Slash commands are suggested as you type.
- **Agent chat:** Claude Code's auto mode.
- **Agent chat:** A chat whose agent could not start keeps its cards.
- **Linters:** TypeScript's type checks, through the project's own `tsc`.
- **Terminal:** On Windows, every shell VS Code finds is a profile, Git Bash included.
- **Fixes:** On macOS, programs Glint starts no longer take each other's output.

### Language servers

Glint starts the language server for a file's language and shows what it says: problems as
squiggles in the editor and as a list in the Problems panel, completion as you type, a hover
card with the type and the documentation, and go to definition.

- Find references lists every place a symbol is used, across files.
- Rename changes a symbol everywhere at once, and a notification says how many places in
  how many files it changed.
- Quick fixes are the server's code actions for the problem under the caret.

### Changes

The Changes tab can compare the current branch with the branch it started from, so you can
read everything a branch adds before you merge it. Each file in the list has a menu with
what you can do with it.

### Git

When Git asks for an SSH passphrase or a password, Glint asks for it in its own dialog
instead of a terminal prompt nobody sees.

## 0.2.0 — 2026-11-25

- **Windows and Linux:** Glint runs on Windows and Linux: an installer for Windows, an app folder and `install.sh` for Linux.
- **Windows and Linux:** Window buttons and the ☰ menu in the title bar, and VS Code's keys for each system.
- **Updates:** Every system updates itself from the same signed feed.
- **Linters:** ESLint, Biome, Ruff and Clippy, the ones your project installs.
- **Terminal:** File paths are links that open the file at its line; `⌘`-click opens links.
- **Tabs:** `Ctrl+1…9` open the tab at that place in the focused island.
- **Past Chats:** Codex's and Cursor's chats are listed too, and every row names its agent.
- **Agent chat:** No jump as a chat opens; one click picks the agent and the model.

### Windows and Linux

Glint now runs on Windows and Linux as well as macOS. On Windows, the installer puts Glint
in your user's folder, without administrator rights. On Linux,
`curl -fsSL https://tryglint.dev/install.sh | sh` puts it in your home folder. Folders, the
terminal and the importers follow the conventions of the system Glint runs on.

### Linters

Glint runs the linters your project already has (ESLint, Biome, Ruff, Clippy) and shows
their problems in the editor. Nothing is installed globally.

## 0.1.3 — 2026-11-24

- **Agent chat:** Cursor's past chats.
- **Agent chat:** Pick the agent in the command palette, or the agent and its model on cards.
- **Welcome page:** New File and Settings open their tabs.
- **First run:** An accent and the grays beside dark and light.
- **Themes:** shadcn styles, beside the colors.

## 0.1.2 — 2026-11-24

- **Agent chat:** Cursor, over the Agent Client Protocol.
- **Welcome page:** What is not built yet is tagged Soon.

## 0.1.1 — 2026-11-24

- **First run:** One page that welcomes you and sets Glint up.

## 0.1.0 — 2026-11-24

- **Islands:** Files, Git, the editor, the terminal and the agent chat in panels you show and hide with `⌘B`, `⌘J` and `⌥⌘B`.
- **Editor:** VS Code's editing commands, 81 languages, soft wrap, and zoom with `⌘+` and `⌘−`.
- **Git:** Stage and commit, diffs side by side, history as a commit graph, branches and stashes.
- **Agent chat:** Claude Code and OpenAI Codex behind Glint's own interface (`⌘L`), chats in tabs, dictation.
- **Media:** Images, video and audio open in a viewer.
- **Terminal:** Pick the shell a new terminal runs.
- **Themes:** shadcn color themes.
- **Updates:** Glint updates itself from signed releases.
