//! The history graph: which lane each commit's dot sits in and how the lanes run
//! through its row, as VS Code's source control graph lays them out.
//!
//! A lane is a line of history on its way down to a commit that is still to come
//! (a parent of one shown above). Commits arrive children first; each row takes
//! the lanes the row above left open, ends the ones that waited for its commit at
//! the dot, and opens one for every parent: the first parent goes on in the dot's
//! lane, a merge's other parents get lanes of their own at the right. A lane that
//! ended lets the ones right of it move over.
//!
//! [`Layout`] is pure and lays a history out page by page; the Git tool paints its rows.

use std::collections::HashMap;

use glint_platform::num::saturate;
use glint_project::git::CommitInfo;

/// Colors a lane without a branch of note cycles through.
pub const PALETTE: u8 = 5;

/// What colors a lane and the dots on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LaneColor {
    /// The checked-out branch.
    Head,
    /// Its upstream.
    Upstream,
    /// The remote's default branch: what the work started from.
    Base,
    /// One of the palette's colors (`0..PALETTE`).
    Palette(u8),
}

/// How a commit's dot looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
    /// A commit.
    Commit,
    /// A commit with several parents.
    Merge,
    /// What is checked out.
    Head,
}

/// Where a line that enters a row at its top goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    /// Into the row's dot: the lane waited for this commit.
    Dot,
    /// On to the row below, in this column.
    Bottom(usize),
}

/// A line from the top edge of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopLine {
    /// The column it enters in.
    pub from: usize,
    /// Where it goes.
    pub to: To,
    /// Its color.
    pub color: LaneColor,
}

/// One commit's row of the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    /// The column of the dot.
    pub column: usize,
    /// The dot's color.
    pub color: LaneColor,
    /// The dot's look.
    pub node: Node,
    /// The lines that come in from the row above, left to right.
    pub top: Vec<TopLine>,
    /// The lines from the dot down to the row below, one for each parent: the
    /// column each leaves in and its color. The first parent's is the dot's
    /// column.
    pub bottom: Vec<(usize, LaneColor)>,
    /// How many columns the row takes.
    pub columns: usize,
}

/// A lane left open by a row: the commit it leads to and its color.
#[derive(Clone, Copy, Debug)]
struct Lane {
    target: u32,
    color: LaneColor,
}

/// The graph of a history read page by page: [`Layout::extend`] lays out the next commits from the
/// lanes the last row left open, so a page costs its own commits and nothing before them, and gives
/// the rows that all of them at once give.
#[derive(Debug, Default)]
pub struct Layout {
    /// A number for every commit id met, as a commit or as a parent.
    ids: HashMap<String, u32>,
    /// The commits that carry a branch of note, by id number.
    marks: HashMap<u32, LaneColor>,
    /// The checked-out commit.
    head: Option<String>,
    /// The next palette color a lane takes.
    palette: u8,
    /// The lanes the last row left open.
    open: Vec<Lane>,
    rows: Vec<GraphRow>,
}

impl Layout {
    /// An empty graph. `head` is the checked-out commit; `marks` the commits that
    /// carry a branch of note, by id, whose color the line takes from there down. They
    /// are known before the commits are read, so a merge's line can take the color of
    /// a branch it brings in from a page still to come.
    pub fn new(head: Option<&str>, marks: impl IntoIterator<Item = (String, LaneColor)>) -> Self {
        let mut layout = Self {
            head: head.map(str::to_owned),
            ..Self::default()
        };
        for (oid, color) in marks {
            let id = layout.id_of(&oid);
            layout.marks.entry(id).or_insert(color);
        }
        layout
    }

    /// The rows laid out so far, one for each commit given.
    pub fn rows(&self) -> &[GraphRow] {
        &self.rows
    }

    fn id_of(&mut self, oid: &str) -> u32 {
        if let Some(id) = self.ids.get(oid) {
            return *id;
        }
        let id = saturate::<u32>(self.ids.len());
        self.ids.insert(oid.to_owned(), id);
        id
    }

    fn next_color(&mut self) -> LaneColor {
        let color = LaneColor::Palette(self.palette);
        self.palette = (self.palette + 1) % PALETTE;
        color
    }

    /// Lays out the next `commits` (children before parents, as `git log
    /// --topo-order` gives them), after the ones given before.
    pub fn extend(&mut self, commits: &[CommitInfo]) {
        self.rows.reserve(commits.len());
        for commit in commits {
            let row = self.push(commit);
            self.rows.push(row);
        }
    }

    fn push(&mut self, commit: &CommitInfo) -> GraphRow {
        let id = self.id_of(&commit.oid);
        let parents: Vec<u32> = commit.parents.iter().map(|p| self.id_of(p)).collect();
        let label = self.marks.get(&id).copied();
        let above = std::mem::take(&mut self.open);
        let incoming = above.iter().position(|lane| lane.target == id);
        let column = incoming.unwrap_or(above.len());

        let mut open: Vec<Lane> = Vec::with_capacity(above.len() + parents.len());
        let mut top = Vec::with_capacity(above.len());
        let mut first_parent_placed = false;
        for (from, lane) in above.iter().enumerate() {
            if lane.target != id {
                top.push(TopLine {
                    from,
                    to: To::Bottom(open.len()),
                    color: lane.color,
                });
                open.push(*lane);
                continue;
            }
            top.push(TopLine {
                from,
                to: To::Dot,
                color: lane.color,
            });
            // The first lane that waited for the commit goes on to its first
            // parent; the others end here.
            if !first_parent_placed && let Some(parent) = parents.first() {
                open.push(Lane {
                    target: *parent,
                    color: label.unwrap_or(lane.color),
                });
                first_parent_placed = true;
            }
        }
        let mut bottom = Vec::with_capacity(parents.len());
        for (nth, parent) in parents.iter().enumerate() {
            if nth == 0 && first_parent_placed {
                bottom.push((column, open[column].color));
                continue;
            }
            let noted = if nth == 0 {
                label
            } else {
                self.marks.get(parent).copied()
            };
            let color = match noted {
                Some(color) => color,
                None => self.next_color(),
            };
            bottom.push((open.len(), color));
            open.push(Lane {
                target: *parent,
                color,
            });
        }
        let color = match (bottom.first(), incoming) {
            (Some((_, color)), _) => *color,
            (None, Some(at)) => label.unwrap_or(above[at].color),
            (None, None) => match label {
                Some(color) => color,
                None => self.next_color(),
            },
        };
        let node = if self.head.as_deref() == Some(commit.oid.as_str()) {
            Node::Head
        } else if parents.len() > 1 {
            Node::Merge
        } else {
            Node::Commit
        };
        let columns = above.len().max(open.len()).max(column + 1);
        self.open = open;
        GraphRow {
            column,
            color,
            node,
            columns,
            top,
            bottom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(oid: &str, parents: &[&str]) -> CommitInfo {
        CommitInfo {
            oid: oid.to_string(),
            short_oid: oid.to_string(),
            author_name: String::new(),
            author_email: String::new(),
            time: 0,
            summary: oid.to_string(),
            body: String::new(),
            date: String::new(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            refs: Vec::new(),
        }
    }

    /// Histories, newest commit first, and the graph drawn for each. A line is a commit with
    /// its parents, the lines that come in from the row above, the dot, the lines that go
    /// down from it, and how many columns the row takes:
    ///
    /// - `0a>*` is a line in column 0 of color `a` that ends in the dot, `1b>0` one that goes
    ///   on in column 0 of the row below;
    /// - `*0a` is a commit in column 0, `M0a` a merge, `@0a` what is checked out (its name
    ///   has the `@` too);
    /// - `a` to `e` are the palette's colors; `H`, `U` and `B` those of the checked-out
    ///   branch, its upstream and the remote's default branch, written after the name of the
    ///   commit each of them is at.
    const GRAPHS: [&str; 6] = [
        // One line of commits: one lane.
        "c(b) -> *0a 0a /1
         b(a) -> 0a>* *0a 0a /1
         a() -> 0a>* *0a /1",
        // A merge opens a lane for what it brings in, and it joins again where it left.
        "n(m) -> *0a 0a /1
         m(b,f) -> 0a>* M0a 0a 1b /2
         f(a) -> 0a>0 1b>* *1b 1b /2
         b(a) -> 0a>* 1b>1 *0a 0a /2
         a() -> 0a>* 1b>* *0a /2",
        // A lane that ends lets the one at its right move over.
        "s(q) -> *0a 0a /1
         t(r) -> 0a>0 *1b 1b /2
         q() -> 0a>* 1b>0 *0a /2
         r() -> 0b>* *0b /1",
        // The branches of note color their line from their commit down.
        "m@H(b,f) -> @0H 0H 1a /2
         f(a) -> 0H>0 1a>* *1a 1a /2
         bU(a) -> 0H>* 1a>1 *0U 0U /2
         a() -> 0U>* 1a>* *0U /2",
        // A merge's line has the color of the branch of note it brings in.
        "m(b,f) -> M0a 0a 1B /2
         fB(a) -> 0a>0 1B>* *1B 1B /2",
        // After its fifth color the palette starts again.
        "t0(z) -> *0a 0a /1
         t1(z) -> 0a>0 *1b 1b /2
         t2(z) -> 0a>0 1b>1 *2c 2c /3
         t3(z) -> 0a>0 1b>1 2c>2 *3d 3d /4
         t4(z) -> 0a>0 1b>1 2c>2 3d>3 *4e 4e /5
         t5(z) -> 0a>0 1b>1 2c>2 3d>3 4e>4 *5a 5a /6",
    ];

    /// A row as [`GRAPHS`] writes it.
    fn drawn(row: &GraphRow) -> String {
        let color = |color: LaneColor| match color {
            LaneColor::Head => 'H',
            LaneColor::Upstream => 'U',
            LaneColor::Base => 'B',
            LaneColor::Palette(n) => char::from(b'a' + n),
        };
        let mut out: Vec<String> = Vec::new();
        for line in &row.top {
            let to = match line.to {
                To::Dot => "*".to_owned(),
                To::Bottom(column) => column.to_string(),
            };
            out.push(format!("{}{}>{to}", line.from, color(line.color)));
        }
        let node = match row.node {
            Node::Commit => '*',
            Node::Merge => 'M',
            Node::Head => '@',
        };
        out.push(format!("{node}{}{}", row.column, color(row.color)));
        for (column, lane) in &row.bottom {
            out.push(format!("{column}{}", color(*lane)));
        }
        out.push(format!("/{}", row.columns));
        out.join(" ")
    }

    #[test]
    fn lanes_run_as_vs_code_draws_them() {
        for graph in GRAPHS {
            let (mut commits, mut marks, mut head) = (Vec::new(), Vec::new(), None);
            let lines: Vec<(&str, &str)> = graph
                .lines()
                .map(|line| line.trim().split_once(" -> ").expect("a commit -> its row"))
                .collect();
            for (written, _) in &lines {
                let (name, parents) = written.split_once('(').expect("name(parents)");
                let oid = name.trim_end_matches(['@', 'H', 'U', 'B']);
                if name.contains('@') {
                    head = Some(oid);
                }
                for (letter, color) in [
                    ('H', LaneColor::Head),
                    ('U', LaneColor::Upstream),
                    ('B', LaneColor::Base),
                ] {
                    if name.contains(letter) {
                        marks.push((oid.to_owned(), color));
                    }
                }
                let parents: Vec<&str> = parents
                    .trim_end_matches(')')
                    .split(',')
                    .filter(|parent| !parent.is_empty())
                    .collect();
                commits.push(commit(oid, &parents));
            }
            let mut layout = Layout::new(head, marks);
            layout.extend(&commits);
            let rows: Vec<String> = layout.rows().iter().map(drawn).collect();
            let expected: Vec<&str> = lines.iter().map(|(_, row)| *row).collect();
            assert_eq!(rows, expected, "{graph}");
        }
    }

    /// Laying a history out page by page gives the rows one layout of all of it gives, for random
    /// histories with merges, roots, branches of note and pages of any size.
    #[test]
    fn random_extend_equals_layout() {
        use glint_platform::seeds::{self, Rng};

        seeds::run(
            "glint-tools",
            "random_extend_equals_layout",
            seeds::DEFAULT_ITERATIONS,
            |rng: &mut Rng| {
                // Commits in the order they were made, each on earlier ones: newest
                // first, that is children before parents.
                let count = rng.in_range(1..120);
                let mut made: Vec<CommitInfo> = Vec::with_capacity(count);
                for n in 0..count {
                    let mut parents: Vec<String> = Vec::new();
                    if n > 0 && !rng.chance(5) {
                        // Mostly the latest few: lines of history that run along.
                        let back = rng.in_range(1..n.min(6) + 1);
                        parents.push(format!("c{}", n - back));
                        while parents.len() < 3 && rng.chance(20) {
                            let other = format!("c{}", rng.below(n));
                            if !parents.contains(&other) {
                                parents.push(other);
                            }
                        }
                    }
                    let parents: Vec<&str> = parents.iter().map(String::as_str).collect();
                    made.push(commit(&format!("c{n}"), &parents));
                }
                made.reverse();
                let notes = [
                    LaneColor::Head,
                    LaneColor::Upstream,
                    LaneColor::Base,
                    LaneColor::Palette(3),
                ];
                let mut marks: HashMap<String, LaneColor> = HashMap::new();
                for c in &made {
                    if rng.chance(10)
                        && let Some(note) = rng.pick(&notes)
                    {
                        marks.insert(c.oid.clone(), *note);
                    }
                }
                let head = rng.pick(&made).map(|c| c.oid.clone());
                let mut whole = Layout::new(head.as_deref(), marks.clone());
                whole.extend(&made);

                let mut paged = Layout::new(head.as_deref(), marks);
                let mut pages = Vec::new();
                let mut at = 0;
                while at < made.len() {
                    let size = rng.in_range(1..40).min(made.len() - at);
                    paged.extend(&made[at..at + size]);
                    pages.push(size);
                    at += size;
                }
                assert_eq!(
                    paged.rows(),
                    whole.rows(),
                    "pages {pages:?} of {count} commits"
                );
            },
        );
    }
}
