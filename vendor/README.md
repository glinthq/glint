# Vendored dependencies

## gpui-pre 0.3.16 (GPUI) with the window-zoom, SVG, font and clipping patches

`vendor/gpui-pre` is [gpui-pre 0.3.16](https://crates.io/crates/gpui-pre) from crates.io
(Apache-2.0, see `LICENSE-APACHE`) with four Glint patches. The root `Cargo.toml` uses it
through `[patch.crates-io]`, and `exclude = ["vendor"]` keeps it out of the workspace.

### Window zoom

**Why:** ⌘+ / ⌘− should zoom the whole window, as in VS Code and Cursor. GPUI has no
such feature. Glint lays out in pixel metrics, so `rem_size` cannot do it, and scaling
every size by hand would touch about 900 call sites. The patch zooms at the window
instead, the way a browser zooms a page.

**What the patch does.** Each change is marked `Glint patch (window zoom)` in the source.

- `src/window.rs`:
  - a `zoom` field on `Window`, plus `Window::zoom()` and `Window::set_zoom(zoom, cx)`
    (clamped to 0.25–5);
  - `bounds_changed` uses a scale factor of `platform × zoom`, a viewport of
    `content / zoom` and a mouse position of `platform / zoom`;
  - `dispatch_event` passes every platform event through `PlatformInput::unzoomed`;
  - what a client-decorated window (Linux) tells its compositor goes back to the
    platform's points: `set_client_inset` and `set_client_corner_radii` multiply by
    the zoom, `show_window_menu` multiplies its position;
  - `window_bounds()` gives its size in the window's logical pixels, like the viewport
    and the mouse position it is compared with (gpui-component's window frame finds
    its resize edges from the two). `platform_window_bounds()` is the unzoomed value,
    for saving and restoring a window.
- `src/interactive.rs`: `PlatformInput::unzoomed(zoom)` divides every position by the
  zoom: mouse, scroll, pinch, touch, long press, touch drag, back gesture and file drop.
  It also divides pixel scroll deltas, so content follows the fingers. Line deltas and
  pressure stay as they are.
- `src/platform.rs`: `PlatformInputHandler` gives IME geometry to the platform in window
  points, multiplied by the zoom (`bounds_for_range`, `selection_bounds_for_range`,
  `selected_bounds`, `element_bounds`). It divides the points it receives
  (`character_index_for_point`) by the zoom. This keeps the IME candidate window next
  to the caret.
- `Cargo.toml`: the `[[example]]`, `[[bench]]` and `[[test]]` targets are removed,
  because their sources are not vendored.

At zoom 1.0, which is always the case unless the app calls `set_zoom`, GPUI behaves
exactly as upstream.

Drop the patch altogether when GPUI can zoom a window itself.

### SVG pictures

**Why:** an SVG can name another picture (`<image href="…">`), and the library that reads SVGs
(usvg) opens whatever path is there: any file on the computer, and on Windows one on another
computer. An SVG in a Markdown text or a project was often written by somebody else, and drawing it
should open nothing.

**What the patch does:** in `src/svg_renderer.rs` the renderer's options answer "no" to every
picture that an SVG names, marked `Glint patch (SVG pictures)`. One written into the SVG itself
(`data:`) is drawn as before. `crates/glint-ui/tests/svg.rs` checks both.

Drop it when GPUI's own renderer opens no files.

### Fonts that stand in for missing letters

**Why:** a font without Cyrillic (Anthropic Sans, for one) leaves Russian letters to a font the
system picks. On macOS that is Helvetica, heavier than the text around it when that is semibold,
and not the system's own font that the settings ask for. GPUI takes fallbacks only with each
`Font`, while an element, a theme and the kit name a family alone, in some hundred places.

**What the patch does:** in `src/text_system.rs`, `TextSystem::set_family_fallbacks` keeps a list of
fallbacks per family, and a font asked for without fallbacks of its own gets its family's.
Marked `Glint patch (family fallbacks)`. `Theme::resolve_fonts` in `glint-theme` sets the lists;
`crates/glint-app/tests/ui_font.rs` checks what reaches the platform.

Drop it when GPUI keeps fallbacks per family itself.

### Clip edges

**Why:** at a zoom or a screen scale that is not a power of two, a place that clips what is in it
could show one line of the screen's pixels past its edge. Under the fade at the end of a chat that
line was as bright as the text above the fade. GPUI rounds a clip outward, to the next pixel, and
what it fills or lays out to the nearest one, and the two came apart twice:

- layout puts every edge on a device pixel and says where it is in logical pixels, and on the way
  back the number may come out a few ten-thousandths off;
- a place with a border was clipped at the border's width as asked for, 2.88 device pixels at a zoom
  of 144% on a Retina screen, while the border is laid out and painted 3 wide.

**What the patch does**, marked `Glint patch (clip edges)`:

- in `src/window.rs`, `cover_bounds` takes an edge that is less than 1/64 of a device pixel outside
  a pixel for one that is on it. Any other edge is rounded outward as before. The bounds of shadows
  go through the same function and lose the same extra pixel;
- in `src/style.rs`, `overflow_mask` rounds a border's width as layout and paint do, for which
  `src/elements/div.rs` gives it the scale.

`crates/glint-kit/tests/window.rs` checks both (`what_is_cut_ends_at_the_edges_of_its_place`), and
that an edge inside a pixel keeps the pixel (`a_cut_inside_a_pixel_keeps_the_pixel`).

Drop it when GPUI rounds the edges of a clip and of a fill to the same pixel itself.

### Upgrading GPUI

1. Copy `src`, `build.rs`, `README.md`, `LICENSE-APACHE`, `resources` and `Cargo.toml` from
   the new release.
2. Drop the example, bench and test targets from `Cargo.toml`.
3. Re-apply the marked changes: `patch -p1` of the diff below applies most of them; check
   every marker is back: `Glint patch (window zoom)` (12 in 0.3.16),
   `Glint patch (SVG pictures)` (1), `Glint patch (family fallbacks)` (3) and
   `Glint patch (clip edges)` (2).
4. One GPUI step at a time, when gpui-kit releases, in a branch of its own.

Until 0.3.16, `vendor/gpui-component` held a patch that made submenus open on the side they
fit from their first frame. gpui-component 0.13 does that itself, and the patch was dropped.

To see the current patches:

```bash
# Cargo does not unpack a crate that [patch.crates-io] replaces: fetch the release.
curl -L https://static.crates.io/crates/gpui-pre/gpui-pre-0.3.16.crate | tar xz -C /tmp
diff -ru /tmp/gpui-pre-0.3.16/src vendor/gpui-pre/src
```

## tree-sitter-scss 1.0.0 with a build script MSVC accepts

`vendor/tree-sitter-scss` is [tree-sitter-scss 1.0.0](https://crates.io/crates/tree-sitter-scss)
from crates.io (MIT) with one line changed. The root `Cargo.toml` uses it through
`[patch.crates-io]`. `LICENSE` is the upstream repository's MIT text, which the crate does not ship.

**Why:** its build script (`bindings/rust/build.rs`) passes `-Wno-unused-parameter` to
whatever C compiler builds the grammar. `cl.exe` refuses it ("D8021: invalid numeric
argument"), so the crate does not build for Windows, and 1.0.0 is its newest release.

**What the patch does:** `flag` became `flag_if_supported`, marked `Glint patch (MSVC)`:
the flag goes to a compiler that takes it and to no other. Nothing else differs from the
release.

Drop it when a release of the grammar builds with MSVC.

## tree-sitter-powershell 0.26.6 with one statement terminator

`vendor/tree-sitter-powershell` is [tree-sitter-powershell 0.26.6](https://crates.io/crates/tree-sitter-powershell)
from crates.io (MIT, see `LICENSE`), its newest release, with one change. The root
`Cargo.toml` uses it through `[patch.crates-io]`.

**Why:** an incremental parse could differ from a fresh parse of the same text
(`edits_the_random_tests_found` in
`crates/glint-syntax/tests/incremental.rs`, found on CI). The external scanner
(`src/scanner.c`) tries a bare `--` first when it is valid, and skips spaces and tabs
while looking for it. A skip cannot be undone, so when there is no `--`, the empty
`_statement_terminator` after it starts past the blanks. Where `--` is not valid, the
terminator starts before them. A reparse that reuses a subtree can reach the same byte
in another parse state than a fresh parse, and then a statement ends before the space
before `}` in one tree and after it in the other.

**What the patch does:** `scan_statement_terminator` skips spaces and tabs itself before
it marks the token's end, marked `Glint patch (statement terminator)`. The terminator is
then in the same place in every parse state. Nothing else differs from the release.

To see the patch:

```bash
diff -ru ~/.cargo/registry/src/index.crates.io-*/tree-sitter-powershell-0.26.6/src vendor/tree-sitter-powershell/src
```

Drop it when a release of the grammar places the terminator the same way in every state.

## tree-sitter 0.26.13 with a fix of 0.27.1

`vendor/tree-sitter` is [tree-sitter 0.26.13](https://crates.io/crates/tree-sitter) from
crates.io (MIT, see `LICENSE`) with one change. The root `Cargo.toml` uses it through
`[patch.crates-io]`.

**Why:** the parser never ended on some broken texts, in TypeScript, TSX and Objective-C++ among
others: about one random text in a million (`parsing_ends_on_broken_text` in
`crates/glint-syntax/tests/adversarial.rs`). The release that fixes it, 0.27.1, cannot be used
yet: tree-sitter-perl asks for 0.26, and a program links only one tree-sitter.

**What the patch does:** in `src/parser.c`, `ts_parser__do_all_potential_reductions` goes on to the
version that took a removed one's place instead of stepping over it, marked
`Glint patch (removed version)`. It is the line 0.27.1 has. Nothing else differs from the
release; `Cargo.lock` and `Cargo.toml.orig` are left out.

To see the patch:

```bash
curl -L https://static.crates.io/crates/tree-sitter/tree-sitter-0.26.13.crate | tar xz -C /tmp
diff -ru /tmp/tree-sitter-0.26.13/src vendor/tree-sitter/src
```

Drop it when every grammar takes tree-sitter 0.27.1 or later.
