//! The counts on the title bar's bell and on its Chats button.

use glint_base::notifications::Notification;
use glint_platform::num::saturate;
use gpui_kit::{Pixels, TestAppContext, VisualTestContext, point, px};

use crate::common::{self, Project};

/// How many characters the count at the corner of the button `id` has; none when no count is
/// drawn. The words themselves are not in the kit's tree, but the badge is as wide as they
/// are: 6 px a character with the tests' font, and an eighth of a rem at each side.
fn count_length(cx: &mut VisualTestContext, id: &'static str) -> Option<usize> {
    cx.run_until_parked();
    common::frame(cx);
    let button = cx.debug_bounds(id).expect("the button");
    let corner = button.top_right();
    let mut badges: Vec<Pixels> = cx.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .into_iter()
            .map(|quad| quad.bounds.map(|side| px(side.0 / scale)))
            .filter(|quad| {
                quad.contains(&point(corner.x - px(1.), corner.y + px(4.)))
                    && quad.size.height < px(16.)
            })
            .map(|quad| quad.size.width)
            .collect()
    });
    // GPUI paints a round quad in parts, each with the whole one's bounds.
    badges.dedup();
    assert!(badges.len() <= 1, "one count on {id}: {badges:?}");
    badges.first().map(|width| {
        // One character is narrower than the badge's least width.
        if *width < px(14.) {
            1
        } else {
            saturate::<usize>(((f32::from(*width) - 3.5) / 6.).round())
        }
    })
}

/// A count over nine reads "9+": as long at a hundred as at ten. Nothing is drawn at zero.
#[gpui_kit::test]
fn a_count_on_an_icon(cx: &mut TestAppContext) {
    let project = Project::rust();
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let lengths = [
        (0, None),
        (1, Some(1)),
        (9, Some(1)),
        (10, Some(2)),
        (100, Some(2)),
    ];

    let mut said = 0;
    for (count, length) in lengths {
        cx.update(|_, cx| {
            workspace.update(cx, |ws, cx| {
                for notice in said..count {
                    ws.notify(Notification::info(format!("Notice {notice}")), cx);
                }
            })
        });
        said = count;
        assert_eq!(count_length(cx, "title-bell"), length, "{count} unread");
    }

    for (count, length) in lengths.into_iter().chain([(0, None)]) {
        cx.update(|_, cx| glint_agent_ui::agent::chats_list::set_task_gates(1, count, cx));
        assert_eq!(count_length(cx, "title-agents"), length, "{count} waiting");
    }
}
