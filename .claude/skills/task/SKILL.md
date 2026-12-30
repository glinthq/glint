---
name: task
description: Makes a task folder in .glint/tasks/, or adds a decision or a pain point to one. Use when the owner asks to write something down as a task, or when a decision or a pain point of a task's work comes up.
argument-hint: <title> | <NNN> decision <text> | <NNN> pain <text>
---

# Task: $ARGUMENTS

The format is in `.glint/tasks/README.md`. Read it first; it wins over this file.

## `/task <title>`: a new task

1. **The number.** Add one to the largest task directory number in the main
   checkout's `.glint/tasks/`. Start at 001 when empty. Ignore branches, linked
   checkouts and spec files. `glint.work.alsoNumbered` only feeds Import Specs.
   Names start with the number and `-` (`065-tasks-format`). Write it with three digits.
2. **The slug.** The title's first four words of ASCII letters and digits, lower case, joined
   by `-`, at most 32 characters; Cyrillic transliterated (`Почини мигание` →
   `pochini-miganie`).
3. **The folder.** Make `.glint/tasks/NNN-slug/` with three files. `task.json`, where
   `"number"` is the number without its zeros and quotes in the title are escaped (`\"`):

   ```json
   {
     "version": 1,
     "number": NNN,
     "title": "<title>",
     "stage": "inbox",
     "created": "YYYY-MM-DD",
     "autostart": true,
     "docs": { "description": "description.md", "notes": "notes.md" },
     "roles": {},
     "steps": [],
     "review": [],
     "chats": [],
     "activity": { "events": [], "seen": 0 },
     "run": {}
   }
   ```

   `description.md`: what and why, from the owner's words, without the title. `notes.md`: empty.
   Never edit `task.json` after that: Glint and `"$GLINT" task` write it.

   `.glint` is not in git, so there is nothing to commit: an inbox task lives in the main checkout
   until an agent takes it.
4. Say the folder's path and number.

## `/task <NNN> decision <text>` and `/task <NNN> pain <text>`

For a JSON task, use the main checkout's task directory as `GLINT_TASK` and run
`"$GLINT" task decision "text"` or `"$GLINT" task note "text"`. Only a task chat that Glint
started has `GLINT` set. Elsewhere on macOS and Linux run the script below, which adds the item
to the notes file that `docs.notes` in `task.json` names, under the lock Glint's own writers
hold: an edit without it can lose what Glint writes at the same moment. Give it the task's
folder, the section (`Decisions` for a decision, `Notes` for a pain point) and the text:

```python
import fcntl, json, os, sys
folder, section, text = sys.argv[1:]
with open(os.path.join(folder, "task.json.lock"), "a") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)  # Waits for Glint's write; closing the file lets go.
    with open(os.path.join(folder, "task.json"), encoding="utf-8") as file:
        path = os.path.join(folder, json.load(file)["docs"]["notes"])
    with open(path, encoding="utf-8", newline="") as file:
        lines = file.read().splitlines()
    heading = "## " + section
    if heading not in lines:
        lines += ([""] if lines and lines[-1] else []) + [heading, ""]
    at = lines.index(heading) + 1
    while at < len(lines) and not lines[at].startswith("## "):
        at += 1
    while not lines[at - 1].strip() and at - 1 > lines.index(heading) + 1:
        at -= 1
    lines.insert(at, "- " + " ".join(text.split()))
    with open(path + ".tmp", "w", encoding="utf-8") as file:
        file.write("\n".join(lines) + "\n")
    os.replace(path + ".tmp", path)
```

Save it to a temporary file outside the repository and run
`python3 <file> <folder> Notes "text"`. On Windows, ask the owner to add the item in Work.
Never edit `task.json`. Leave it out of git.

For a legacy Markdown task only:

1. Find the task's live copy: in this checkout if you are in its worktree (its `branch` is
   this branch), otherwise the main checkout's. Never edit a task folder in another
   checkout: the one-writer rule in `.glint/tasks/README.md`.
2. Append to the end of its section, making the section if it is missing:
   - decision: `## Decisions`, as the next item of the list there;
   - pain: `## Pain points`, as `- YYYY-MM-DD: <text>`.
3. In a worktree, commit only that file: `git commit --only -m "docs: a decision of task NNN" --
   .glint/tasks/NNN-slug/task.md`. In the main checkout, leave it uncommitted.
