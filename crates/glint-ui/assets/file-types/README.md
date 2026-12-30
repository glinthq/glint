# File-type icons

The glyphs `FileIcon` draws: VS Code's **Seti** file icon theme, the default in VS
Code and Cursor, so a file looks the way it does there.

- `*.svg` — glyphs from [seti-ui](https://github.com/jesseweed/seti-ui) (MIT,
  `LICENSE-seti-ui.md`), plus `erlang.svg`, `nix.svg`, `visualbasic.svg` and
  `unity.svg` from [devicon](https://github.com/devicons/devicon) (MIT,
  `LICENSE-devicon.txt`) for languages Seti has no glyph for. They are drawn as
  single-color masks, tinted per file type.
- `../../src/file_icon/table.rs` — which file names, extensions and VS Code
  language ids get which glyph in which dark/light color, generated from VS
  Code's `extensions/theme-seti/icons/vs-seti-icon-theme.json` (MIT,
  `LICENSE-vscode.txt`) plus Glint's additions (Glint's languages Seti misses,
  lock files, Rust in orange) listed in `generate.py`.

To update, fetch the three sources and run

```sh
python3 generate.py <seti-ui checkout> <vs-seti-icon-theme.json> <devicon/icons dir with *-plain.svg>
```

(devicon's files are expected flat: `erlang-plain.svg`, `nixos-plain.svg`,
`visualbasic-plain.svg`, `unity-plain.svg`).
