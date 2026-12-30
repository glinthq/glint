//! Pure keyboard-navigation arithmetic for pickers and lists.

/// Moves a selection by `delta` rows in a list of `count` rows.
///
/// Single steps (`|delta| == 1`) wrap around when `wrap` is set; larger jumps
/// (page up/down) clamp to the ends. An empty list always yields 0.
pub fn step(current: usize, count: usize, delta: isize, wrap: bool) -> usize {
    if count == 0 {
        return 0;
    }
    let last = count - 1;
    let current = current.min(last);
    if delta == 0 {
        return current;
    }
    if wrap && delta.unsigned_abs() == 1 {
        return if delta > 0 {
            if current == last { 0 } else { current + 1 }
        } else if current == 0 {
            last
        } else {
            current - 1
        };
    }
    if delta > 0 {
        current.saturating_add(delta.unsigned_abs()).min(last)
    } else {
        current.saturating_sub(delta.unsigned_abs())
    }
}

/// Cycles through `count` modes (Tab / Shift-Tab). With no modes, returns 0.
pub fn cycle(current: usize, count: usize, forward: bool) -> usize {
    step(current, count, if forward { 1 } else { -1 }, true)
}

/// Rows a page jump moves: one less than the visible rows, at least one.
pub fn page_size(visible_rows: usize) -> usize {
    visible_rows.saturating_sub(1).max(1)
}

/// The first row from `start` (inclusive) in one direction for which
/// `selectable` holds, wrapping around the ends when `wrap` is set.
pub fn scan_selectable(
    start: usize,
    count: usize,
    forward: bool,
    wrap: bool,
    selectable: impl Fn(usize) -> bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let mut ix = start.min(count - 1);
    for _ in 0..count {
        if selectable(ix) {
            return Some(ix);
        }
        ix = if forward {
            if ix + 1 == count {
                if !wrap {
                    return None;
                }
                0
            } else {
                ix + 1
            }
        } else if ix == 0 {
            if !wrap {
                return None;
            }
            count - 1
        } else {
            ix - 1
        };
    }
    None
}

/// [`step`] that skips rows which cannot be selected (group headings).
///
/// The target of the plain step is used when selectable; otherwise the search
/// continues in the direction of `delta` (wrapping for single steps when
/// `wrap` is set) and then falls back to the opposite direction. `delta == 0`
/// normalizes `current` onto the nearest selectable row at or after it.
/// Returns `None` when no row is selectable.
pub fn step_selectable(
    current: usize,
    count: usize,
    delta: isize,
    wrap: bool,
    selectable: impl Fn(usize) -> bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let target = step(current, count, delta, wrap);
    let forward = delta >= 0;
    let wrap_single = wrap && delta.unsigned_abs() == 1;
    scan_selectable(target, count, forward, wrap_single, &selectable)
        .or_else(|| scan_selectable(target, count, !forward, false, &selectable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_wrap_pages_stop_and_headings_are_passed() {
        // A row, "#" for a heading: the place, the step and where it ends.
        #[rustfmt::skip]
        let rows = [
            ("abc", 0, 1, Some(1)), ("abc", 2, 1, Some(0)), ("abc", 0, -1, Some(2)),
            ("abcdefghij", 0, 8, Some(8)), ("abcdefghij", 5, 8, Some(9)), ("abcdefghij", 4, -8, Some(0)),
            // A place past the end, when a shorter list came.
            ("abc", 50, 0, Some(2)), ("abc", 50, 1, Some(0)),
            // A heading is passed, over an end of the list too; a page stops before one.
            ("#ab#c", 0, 0, Some(1)), ("#ab#c", 2, 1, Some(4)), ("#ab#c", 4, -1, Some(2)),
            ("#ab#c", 1, -1, Some(4)), ("#ab#c", 4, 1, Some(1)), ("#ab#c", 1, -9, Some(1)),
            ("#ab#c", 4, 0, Some(4)), ("ab#", 2, 0, Some(1)),
            ("###", 0, 0, None), ("", 0, 1, None),
        ];
        for (list, at, by, wanted) in rows {
            let is_row = |ix: usize| list.as_bytes()[ix] != b'#';
            let landed = step_selectable(at, list.len(), by, true, is_row);
            assert_eq!(landed, wanted, "{list:?} from {at} by {by}");
        }
        // A list that does not wrap stops at its ends.
        assert_eq!((step(2, 3, 1, false), step(0, 3, -1, false)), (2, 0));
        // Tab goes round the tabs of a picker, both ways, and none is no place.
        assert_eq!((cycle(3, 4, true), cycle(0, 4, false)), (0, 3));
        assert_eq!((cycle(0, 0, true), step(5, 0, 1, true)), (0, 0));
        // A page leaves one row of the last in sight.
        assert_eq!([10, 1, 0].map(page_size), [9, 1, 1]);
    }
}
