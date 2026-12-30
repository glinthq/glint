# Roadmap

What is agreed and not built yet. There are no dates. What each release brought is in
[CHANGELOG.md](CHANGELOG.md).

## Next

- **Chats that an agent starts.** An agent opens chats of its own for parts of its work, and you see
  them beside its chat.
- **One main chat per project.** It knows the project's chats and tasks, starts new ones and tells
  you what needs you.

## Later

- **Ultracode in Claude Code chats**, with the runs of its workflows shown in the thread.
- **A done task leaves no worktree behind.** Glint removes it, loses nothing that is not committed
  or merged, and brings it back when the task is opened again.
- **The store: how many people use an extension**, their ratings and reviews.
- **Extensions with code of their own**, as WebAssembly with permissions you see before you install.
  `crates/glint-extension-host` already runs them; no extension uses it yet.

## Not planned yet

A debugger. Folders on another machine over SSH. Language servers that Glint installs for languages
other than TypeScript. See the README's [known limitations](README.md#known-limitations).

Something missing? Open an issue: a use case is more useful than a feature name.
