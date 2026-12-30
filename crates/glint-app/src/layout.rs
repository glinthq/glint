//! Panel geometry (pure): sizes, limits and the small-window auto-collapse rules
//! of fleet-ux-spec §2 and §4.
//!
//! The work area is the window minus the title bar (38), the info bar (28) and the
//! 8px outer margin. Left and right panels are full height; the bottom panel spans
//! the editor column. When the editor island would get narrower than 360px (or
//! lower than 200px), panels first shrink to their minimum and then collapse:
//! right, then left for width; bottom for height. Collapsed panels keep their
//! remembered size and come back when space returns.

use glint_base::tool_id::Dock;

/// Gap between islands and around the window edge.
pub const GAP: f32 = 8.0;
/// Narrowest editor island before panels collapse.
pub const EDITOR_MIN_WIDTH: f32 = 360.0;
/// Lowest editor island before the bottom panel collapses.
pub const EDITOR_MIN_HEIGHT: f32 = 200.0;
/// Smallest editor split (splits never shrink below this along their axis).
pub const SPLIT_MIN: f32 = 120.0;

/// Size limits of a panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Minimum size.
    pub min: f32,
    /// Default size (double-click on the gutter resets to it).
    pub default: f32,
    /// Maximum as a fraction of the window width (side panels) or of the work area
    /// height (bottom panel).
    pub max_fraction: f32,
}

/// Limits of each dock (fleet-ux-spec §2).
pub fn limits(dock: Dock) -> Limits {
    match dock {
        Dock::Left => Limits {
            min: 200.,
            default: 300.,
            max_fraction: 0.45,
        },
        Dock::Right => Limits {
            min: 240.,
            default: 340.,
            max_fraction: 0.45,
        },
        Dock::Bottom => Limits {
            min: 120.,
            default: 260.,
            max_fraction: 0.70,
        },
    }
}

/// Requested state of one panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelGeometry {
    /// The user wants it open.
    pub open: bool,
    /// Remembered size.
    pub size: f32,
}

impl PanelGeometry {
    /// A panel at its default size.
    pub fn default_for(dock: Dock, open: bool) -> Self {
        Self {
            open,
            size: limits(dock).default,
        }
    }
}

/// Final sizes for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resolved {
    /// Left panel width, when shown.
    pub left: Option<f32>,
    /// Bottom panel height, when shown.
    pub bottom: Option<f32>,
    /// Right panel width, when shown.
    pub right: Option<f32>,
    /// Panels that are open but hidden for lack of space (by [`Dock::index`]).
    pub collapsed: [bool; 3],
    /// Editor island size.
    pub editor: (f32, f32),
}

impl Resolved {
    /// The shown size of `dock`.
    pub fn size(&self, dock: Dock) -> Option<f32> {
        match dock {
            Dock::Left => self.left,
            Dock::Bottom => self.bottom,
            Dock::Right => self.right,
        }
    }
}

/// Clamps a requested panel size for a window of `window` (w, h) logical pixels.
pub fn clamp_size(dock: Dock, size: f32, window: (f32, f32)) -> f32 {
    let l = limits(dock);
    let work_h = work_height(window.1);
    let max = match dock {
        Dock::Bottom => work_h * l.max_fraction,
        _ => window.0 * l.max_fraction,
    };
    size.min(max).max(l.min)
}

/// Height between the title bar and the info bar, minus the margins.
pub fn work_height(window_h: f32) -> f32 {
    let t = glint_theme::Theme::dark();
    (window_h - t.metrics.titlebar_height.as_f32() - t.metrics.statusbar_height.as_f32()).max(0.)
}

/// Resolves panel sizes for a window of `window` (w, h) pixels.
pub fn resolve(window: (f32, f32), panels: [PanelGeometry; 3]) -> Resolved {
    let work_w = (window.0 - 2. * GAP).max(0.);
    let work_h = work_height(window.1);
    let mut size = [0f32; 3];
    let mut shown = [false; 3];
    for dock in Dock::ALL {
        let ix = dock.index();
        shown[ix] = panels[ix].open;
        size[ix] = clamp_size(dock, panels[ix].size, window);
    }
    let editor_w = |size: &[f32; 3], shown: &[bool; 3]| {
        let mut w = work_w;
        for dock in [Dock::Left, Dock::Right] {
            if shown[dock.index()] {
                w -= size[dock.index()] + GAP;
            }
        }
        w
    };
    // Width: shrink side panels to their minimum, then collapse right, then left.
    for dock in [Dock::Right, Dock::Left] {
        let ix = dock.index();
        let deficit = EDITOR_MIN_WIDTH - editor_w(&size, &shown);
        if deficit > 0. && shown[ix] {
            size[ix] = (size[ix] - deficit).max(limits(dock).min);
        }
    }
    let mut collapsed = [false; 3];
    for dock in [Dock::Right, Dock::Left] {
        let ix = dock.index();
        if editor_w(&size, &shown) < EDITOR_MIN_WIDTH && shown[ix] {
            shown[ix] = false;
            collapsed[ix] = true;
        }
    }
    // Height: shrink the bottom panel, then collapse it.
    let b = Dock::Bottom.index();
    if shown[b] {
        let max_bottom = work_h - GAP - EDITOR_MIN_HEIGHT;
        if size[b] > max_bottom {
            size[b] = max_bottom.max(limits(Dock::Bottom).min);
        }
        if work_h - size[b] - GAP < EDITOR_MIN_HEIGHT {
            shown[b] = false;
            collapsed[b] = true;
        }
    }
    let editor_h = if shown[b] {
        work_h - size[b] - GAP
    } else {
        work_h
    };
    let pick = |dock: Dock| shown[dock.index()].then_some(size[dock.index()]);
    Resolved {
        left: pick(Dock::Left),
        bottom: pick(Dock::Bottom),
        right: pick(Dock::Right),
        collapsed,
        editor: (editor_w(&size, &shown).max(0.), editor_h.max(0.)),
    }
}

/// The new size of `dock` while dragging its gutter to `pointer` (window
/// coordinates), clamped to the panel limits.
pub fn drag_size(dock: Dock, pointer: (f32, f32), window: (f32, f32)) -> f32 {
    let t = glint_theme::Theme::dark();
    let raw = match dock {
        Dock::Left => pointer.0 - GAP - GAP / 2.,
        Dock::Right => window.0 - pointer.0 - GAP - GAP / 2.,
        Dock::Bottom => {
            let bottom_edge = window.1 - t.metrics.statusbar_height.as_f32();
            bottom_edge - pointer.1 - GAP / 2.
        }
    };
    clamp_size(dock, raw, window)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panels keep their sizes as long as the editor has its least room. Then the right one
    /// and the left one get narrower and the bottom one lower, and the one that still does not fit
    /// is hidden, the right one first. A closed one is not hidden.
    #[test]
    fn panels_shrink_then_collapse_as_the_window_does() {
        const NONE: [bool; 3] = [false; 3];
        // The window and its open panels; the sizes of the shown ones, the hidden ones, the
        // editor. Panels go left, bottom, right.
        #[rustfmt::skip]
        let rows = [
            ((1440., 900.), [true; 3], [Some(300.), Some(260.), Some(340.)], NONE, (768., 566.)),
            ((960., 600.), [true, false, true], [Some(300.), None, Some(268.)], NONE, (360., 534.)),
            ((800., 600.), [true, false, true], [Some(200.), None, None], [false, false, true], (576., 534.)),
            ((500., 600.), [true, false, true], [None; 3], [true, false, true], (484., 534.)),
            ((1200., 480.), [true, true, false], [Some(300.), Some(206.), None], NONE, (876., 200.)),
            ((1200., 380.), [true, true, false], [Some(300.), None, None], [false, true, false], (876., 314.)),
            ((500., 300.), NONE, [None; 3], NONE, (484., 234.)),
        ];
        for (window, open, [left, bottom, right], collapsed, editor) in rows {
            let panels = Dock::ALL.map(|dock| PanelGeometry::default_for(dock, open[dock.index()]));
            let resolved = Resolved {
                left,
                bottom,
                right,
                collapsed,
                editor,
            };
            assert_eq!(resolve(window, panels), resolved, "{window:?}");
        }
    }

    /// A panel's edge follows the pointer on its gutter, within the panel's limits.
    #[test]
    fn a_dragged_panel_stays_within_its_limits() {
        for (dock, pointer, size) in [
            (Dock::Left, (412., 300.), 400.),
            (Dock::Left, (10., 300.), 200.),
            (Dock::Left, (1400., 300.), 648.),
            (Dock::Right, (1028., 300.), 400.),
            (Dock::Right, (1430., 300.), 240.),
            (Dock::Bottom, (600., 568.), 300.),
            (Dock::Bottom, (600., 860.), 120.),
            (Dock::Bottom, (600., 50.), 583.8),
        ] {
            assert_eq!(
                drag_size(dock, pointer, (1440., 900.)),
                size,
                "{dock:?} {pointer:?}"
            );
        }
    }
}
