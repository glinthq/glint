//! The editor area as a tree of splits (pure): unlimited splits right/down, empty
//! splits close, resizing between neighbours. Panes are identified by an opaque
//! [`PaneId`]; the workspace maps ids to pane entities.

/// Identifies an editor pane.
pub type PaneId = u64;

/// Split orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Members side by side.
    Horizontal,
    /// Members stacked.
    Vertical,
}

impl Axis {
    /// `"horizontal"` / `"vertical"` (layout.json).
    pub fn name(self) -> &'static str {
        match self {
            Axis::Horizontal => "horizontal",
            Axis::Vertical => "vertical",
        }
    }

    /// Parses [`Axis::name`].
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "horizontal" => Some(Axis::Horizontal),
            "vertical" => Some(Axis::Vertical),
            _ => None,
        }
    }
}

/// Where a new split goes relative to an existing pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Left of it.
    Left,
    /// Right of it.
    Right,
    /// Above it.
    Up,
    /// Below it.
    Down,
}

impl Direction {
    /// The axis a split in this direction creates.
    pub fn axis(self) -> Axis {
        match self {
            Direction::Left | Direction::Right => Axis::Horizontal,
            Direction::Up | Direction::Down => Axis::Vertical,
        }
    }

    /// Whether the new pane comes after the existing one.
    pub fn after(self) -> bool {
        matches!(self, Direction::Right | Direction::Down)
    }
}

/// A node of the split tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Member {
    /// One pane.
    Pane(PaneId),
    /// Several members along an axis, with relative sizes.
    Split {
        /// Orientation.
        axis: Axis,
        /// Children (at least two).
        members: Vec<Member>,
        /// Relative sizes (same length as `members`, each > 0).
        flexes: Vec<f32>,
    },
}

impl Member {
    /// All panes, depth first (left to right, top to bottom).
    pub fn panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<PaneId>) {
        match self {
            Member::Pane(id) => out.push(*id),
            Member::Split { members, .. } => members.iter().for_each(|m| m.collect(out)),
        }
    }

    /// Whether `id` is in the tree.
    pub fn contains(&self, id: PaneId) -> bool {
        match self {
            Member::Pane(p) => *p == id,
            Member::Split { members, .. } => members.iter().any(|m| m.contains(id)),
        }
    }

    /// The pane next to `target` in `direction`: the nearest one across the first
    /// split along that axis, `None` when `target` is at that edge.
    pub fn beside(&self, target: PaneId, direction: Direction) -> Option<PaneId> {
        let Member::Split { axis, members, .. } = self else {
            return None;
        };
        let ix = members.iter().position(|m| m.contains(target))?;
        if let Some(found) = members[ix].beside(target, direction) {
            return Some(found);
        }
        if *axis != direction.axis() {
            return None;
        }
        let next = if direction.after() {
            Some(ix + 1).filter(|&i| i < members.len())?
        } else {
            ix.checked_sub(1)?
        };
        let panes = members[next].panes();
        if direction.after() {
            panes.first().copied()
        } else {
            panes.last().copied()
        }
    }

    /// Splits `target`, placing `new` in `direction`. Returns false when `target`
    /// is not in the tree.
    pub fn split(&mut self, target: PaneId, new: PaneId, direction: Direction) -> bool {
        match self {
            Member::Pane(id) if *id == target => {
                let old = Member::Pane(target);
                let added = Member::Pane(new);
                let members = if direction.after() {
                    vec![old, added]
                } else {
                    vec![added, old]
                };
                *self = Member::Split {
                    axis: direction.axis(),
                    members,
                    flexes: vec![1.0, 1.0],
                };
                true
            }
            Member::Pane(_) => false,
            Member::Split {
                axis,
                members,
                flexes,
            } => {
                let Some(ix) = members.iter().position(|m| m.contains(target)) else {
                    return false;
                };
                if *axis == direction.axis() && matches!(members[ix], Member::Pane(_)) {
                    // Same orientation: insert a sibling and halve the target's space.
                    let half = flexes[ix] / 2.0;
                    flexes[ix] = half;
                    let at = if direction.after() { ix + 1 } else { ix };
                    members.insert(at, Member::Pane(new));
                    flexes.insert(at, half);
                    true
                } else {
                    members[ix].split(target, new, direction)
                }
            }
        }
    }

    /// Removes `target`. Splits left with one member collapse into it. Returns
    /// false when `target` is missing or is the last pane.
    pub fn remove(&mut self, target: PaneId) -> bool {
        match self {
            Member::Pane(_) => false,
            Member::Split {
                members, flexes, ..
            } => {
                if let Some(ix) = members
                    .iter()
                    .position(|m| matches!(m, Member::Pane(id) if *id == target))
                {
                    members.remove(ix);
                    let freed = flexes.remove(ix);
                    // Give the space to the neighbour that took the slot.
                    let heir = ix.min(flexes.len().saturating_sub(1));
                    if let Some(f) = flexes.get_mut(heir) {
                        *f += freed;
                    }
                } else if !members.iter_mut().any(|m| m.remove(target)) {
                    return false;
                }
                if members.len() == 1 {
                    let only = members.remove(0);
                    *self = only;
                }
                true
            }
        }
    }

    /// The node at `path` (child indices from this node).
    pub fn at_path(&self, path: &[usize]) -> Option<&Member> {
        let mut node = self;
        for &ix in path {
            match node {
                Member::Split { members, .. } => node = members.get(ix)?,
                Member::Pane(_) => return None,
            }
        }
        Some(node)
    }

    /// The split at `path` (child indices from this node).
    pub fn at_path_mut(&mut self, path: &[usize]) -> Option<&mut Member> {
        let mut node = self;
        for &ix in path {
            match node {
                Member::Split { members, .. } => node = members.get_mut(ix)?,
                Member::Pane(_) => return None,
            }
        }
        Some(node)
    }

    /// Moves the boundary between members `ix` and `ix + 1` of the split at `path`
    /// so that member `ix` gets `fraction` (0..1) of their combined size, keeping
    /// both at least `min_fraction`.
    pub fn resize(&mut self, path: &[usize], ix: usize, fraction: f32, min_fraction: f32) -> bool {
        let Some(Member::Split { flexes, .. }) = self.at_path_mut(path) else {
            return false;
        };
        if ix + 1 >= flexes.len() {
            return false;
        }
        let total = flexes[ix] + flexes[ix + 1];
        let min = min_fraction.clamp(0.0, 0.5);
        let f = fraction.clamp(min, 1.0 - min);
        flexes[ix] = total * f;
        flexes[ix + 1] = total * (1.0 - f);
        true
    }

    /// Resets every split to equal sizes.
    pub fn equalize(&mut self) {
        if let Member::Split {
            members, flexes, ..
        } = self
        {
            flexes.iter_mut().for_each(|f| *f = 1.0);
            members.iter_mut().for_each(Member::equalize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_beside() {
        // 1 on the left; on the right [2 | 4] above 3.
        let mut root = Member::Pane(1);
        assert_eq!(root.beside(1, Direction::Right), None, "one pane");
        assert!(root.split(1, 2, Direction::Right));
        assert!(root.split(2, 3, Direction::Down));
        assert!(root.split(2, 4, Direction::Right));
        // The middle column is [2 | 4] above 3 now; 1 is on the left.
        assert_eq!(root.beside(1, Direction::Right), Some(2));
        assert_eq!(root.beside(2, Direction::Right), Some(4));
        assert_eq!(root.beside(4, Direction::Left), Some(2));
        assert_eq!(root.beside(2, Direction::Left), Some(1));
        assert_eq!(root.beside(3, Direction::Left), Some(1));
        assert_eq!(root.beside(4, Direction::Right), None, "at the edge");
        assert_eq!(root.beside(99, Direction::Right), None);
    }

    /// An island splits on the side that is asked for and shares its space in two; islands beside
    /// each other are one row. The space of a closed one goes to its neighbour, and a row of one
    /// is that island.
    #[test]
    fn splitting_and_closing_islands_shares_the_space() {
        fn split(axis: Axis, parts: &[(Member, f32)]) -> Member {
            let (members, flexes) = parts.iter().cloned().unzip();
            Member::Split {
                axis,
                members,
                flexes,
            }
        }
        let pane = Member::Pane;
        let row = |parts: &[(Member, f32)]| split(Axis::Horizontal, parts);
        let column = split(Axis::Vertical, &[(pane(2), 1.), (pane(3), 1.)]);
        let mut root = pane(1);
        assert!(root.split(1, 2, Direction::Right));
        assert!(root.split(2, 3, Direction::Down));
        assert_eq!(root, row(&[(pane(1), 1.), (column.clone(), 1.)]));
        assert!(root.split(1, 4, Direction::Left));
        let three = row(&[(pane(4), 0.5), (pane(1), 0.5), (column.clone(), 1.)]);
        assert_eq!(root, three);
        assert!(!root.split(99, 5, Direction::Right));
        assert_eq!(root, three);

        assert!(root.remove(4));
        assert_eq!(root, row(&[(pane(1), 1.), (column, 1.)]));
        assert!(root.remove(3));
        assert_eq!(root, row(&[(pane(1), 1.), (pane(2), 1.)]));
        assert!(!root.remove(99));
        assert!(root.remove(1));
        assert_eq!(root, pane(2));
        assert!(!root.remove(2), "the last one stays");
    }

    #[test]
    fn resizing_keeps_the_pair_total_and_minimums() {
        let mut root = Member::Pane(1);
        root.split(1, 2, Direction::Right);
        assert!(root.resize(&[], 0, 0.75, 0.1));
        let Member::Split { flexes, .. } = &root else {
            panic!("split");
        };
        assert_eq!(flexes, &[1.5, 0.5]);
        root.resize(&[], 0, 0.0, 0.1);
        let Member::Split { flexes, .. } = &root else {
            panic!("split");
        };
        assert!((flexes[0] - 0.2).abs() < 1e-6);
        assert!(!root.resize(&[], 1, 0.5, 0.1));
        assert!(!root.resize(&[0], 0, 0.5, 0.1));
        root.equalize();
        let Member::Split { flexes, .. } = &root else {
            panic!("split");
        };
        assert_eq!(flexes, &[1.0, 1.0]);
    }
}
