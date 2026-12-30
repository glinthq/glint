//! In a 1,000,000-line file with 10,000 inlays, 2,000 line-end notes and 500 blocks, soft wrap on,
//! a one-character edit updates the display layers in under 2 ms on the CPU. Line-end notes take no
//! state in the layers (they are drawn from the editor's notes), so they cost an edit nothing; the
//! rest is here.
//!
//! Budget (`cargo perf-test`): an iteration types a character and deletes it, two edits, so under 4
//! ms. Under `cargo test` it runs once, as a check that the edit works.

// A program of its own, as the tests in `tests/` are: there is no library to keep the test out of.
#![allow(clippy::tests_outside_test_module)]

use std::cell::RefCell;
use std::rc::Rc;

use glint_editor::display_map::{
    BlockPlacement, BlockProps, DisplayMap, Inlay, InlayKind, InlaySide, WrapConfig,
};
use glint_text::{ChangeSet, Rope, RopeExt};
use gpui_kit::IntoElement as _;

const LINES: usize = 1_000_000;

/// The file, its layers and the offset typed at, built once a process so that the timed
/// part is the edit alone.
struct Layers {
    rope: Rope,
    map: DisplayMap,
    at: usize,
}

thread_local! {
    static LAYERS: RefCell<Option<Layers>> = const { RefCell::new(None) };
}

fn layers() -> Layers {
    let mut text = String::with_capacity(LINES * 40);
    for i in 0..LINES {
        // Every seventh line (the edited one among them) is long enough to wrap at 80
        // columns.
        if i % 7 == 0 {
            text.push_str(
                "    let value = some_function(argument_one, argument_two, argument_three, \
                 argument_four);\n",
            );
        } else {
            text.push_str("    let x = 1;\n");
        }
    }
    let rope = Rope::from_str(&text);
    drop(text);
    let mut map = DisplayMap::new();
    let mut inlays = Vec::with_capacity(10_000);
    for i in 0..10_000 {
        let row = i * (LINES / 10_000);
        inlays.push(Inlay::hint(
            rope.line_start(row) + 9,
            InlaySide::After,
            ": i32",
        ));
    }
    map.replace_inlays(InlayKind("hint"), inlays, &rope);
    map.wraps.set_config(
        Some(WrapConfig {
            width: 80,
            tab_size: 4,
        }),
        &rope,
        &map.inlays,
    );
    for i in 0..500 {
        map.blocks.insert(
            BlockProps {
                row: i * (LINES / 500) + 3,
                placement: if i % 2 == 0 {
                    BlockPlacement::Below
                } else {
                    BlockPlacement::Above
                },
                height: 2,
                render: Rc::new(|_, _| gpui_kit::Empty.into_any_element()),
            },
            &rope,
        );
    }
    // Warm the block positions, as the first frame does.
    let rows = map.row_count(rope.line_count());
    assert!(rows > LINES + 1_000, "wrapped rows and blocks: {rows}");

    // A character typed in a wrapped row in the middle of the file, then deleted, again
    // and again: the row is wrapped again each time.
    let row = LINES / 2 - (LINES / 2) % 7;
    assert!(map.wraps.row_extra(row) > 0, "row {row} wraps");
    let at = rope.line_start(row) + 6;
    Layers { rope, map, at }
}

/// A character typed in a wrapped row in the middle of the file, then deleted: the row is
/// wrapped again each time.
#[glint_perf_macros::perf(critical)]
fn display_layers_edit() {
    LAYERS.with(|layers_cell| {
        let mut layers_cell = layers_cell.borrow_mut();
        let Layers { rope, map, at } = layers_cell.get_or_insert_with(layers);
        let at = *at;
        for changes in [
            ChangeSet::insert(at, "x"),
            ChangeSet::replace(at..at + 1, ""),
        ] {
            changes.apply(rope);
            std::hint::black_box(map.apply_edit(&changes, rope));
        }
    });
}
