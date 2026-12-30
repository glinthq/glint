# Entries

One file per extension that is not the team's own: `entries/<id>.json`, where `<id>` is the
extension's id (its manifest's `id`).

```json
{ "repository": "https://github.com/you/your-extension", "commit": "<the full 40-character SHA>", "path": "" }
```

| Field | What it is |
|---|---|
| `repository` | the public GitHub repository of its source: `https://github.com/<owner>/<name>`. Its owner is the publisher |
| `commit` | the commit CI builds from, as a full SHA. A new version changes it |
| `path` | the folder of `glint-extension.json` in the repository (empty for its top) |

See `../README.md`, "Publishing an extension".
