//! The kit is shadcn's, one to one: what it draws, compared with what a browser measured in the
//! original (`shadcn/nova.json`), and nothing left out.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glint_kit::dropdown_menu::DropdownMenu as _;
use glint_kit::menu::{PopupMenu, PopupMenuItem};
use glint_kit::menubar::{Menubar, MenubarMenu};
use glint_kit::tokens::{self, Elevation};
use glint_theme::{ShadcnColors, Theme};
use gpui_kit::assets::IconName;
use gpui_kit::{
    App, Bounds, BoxShadow, Hsla, InteractiveElement as _, IntoElement as _, Modifiers,
    ParentElement as _, Pixels, Rgba, ScaledPixels, Styled as _, TestAppContext, VisualTestContext,
    div, point, px, size,
};
use serde_json::Value;

use crate::cases::{self, Ink};
use crate::support::show;

/// Half a pixel for a box.
const NEAR: f64 = 0.5 + 1e-3;
/// 4 of 255 for a channel of a color; `nova.json` keeps three digits of each.
const NEAR_COLOR: f64 = 4. / 255. + 1e-3;

pub const LOOKS: [&str; 2] = ["dark", "light"];

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("shadcn")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

pub fn nova() -> Value {
    serde_json::from_str(&read(&folder().join("nova.json"))).expect("nova.json is JSON")
}

pub fn object(value: &Value) -> &serde_json::Map<String, Value> {
    value.as_object().expect("an object")
}

pub fn numbers(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .expect("an array")
        .iter()
        .map(|n| n.as_f64().expect("a number"))
        .collect()
}

pub fn channels(color: Hsla) -> [f64; 4] {
    let c = Rgba::from(color);
    [c.r.into(), c.g.into(), c.b.into(), c.a.into()]
}

pub fn same_color(measured: &Value, drawn: Hsla) -> bool {
    let drawn = channels(drawn);
    numbers(measured)
        .iter()
        .zip(drawn)
        .all(|(a, b)| (a - b).abs() <= NEAR_COLOR)
}

pub fn set_look(look: &str, cx: &mut App) {
    let mut theme = if look == "dark" {
        Theme::dark()
    } else {
        Theme::light()
    };
    // A layer stands still where it opens.
    theme.motion.animations = false;
    glint_theme::set_theme(theme, cx);
}

/// shadcn's names of the colors, with the kit's.
fn color_names(c: &ShadcnColors) -> [(&'static str, Hsla); 31] {
    [
        ("background", c.background),
        ("foreground", c.foreground),
        ("card", c.card),
        ("card-foreground", c.card_foreground),
        ("popover", c.popover),
        ("popover-foreground", c.popover_foreground),
        ("primary", c.primary),
        ("primary-foreground", c.primary_foreground),
        ("secondary", c.secondary),
        ("secondary-foreground", c.secondary_foreground),
        ("muted", c.muted),
        ("muted-foreground", c.muted_foreground),
        ("accent", c.accent),
        ("accent-foreground", c.accent_foreground),
        ("destructive", c.destructive),
        ("border", c.border),
        ("input", c.input),
        ("ring", c.ring),
        ("chart-1", c.chart_1),
        ("chart-2", c.chart_2),
        ("chart-3", c.chart_3),
        ("chart-4", c.chart_4),
        ("chart-5", c.chart_5),
        ("sidebar", c.sidebar),
        ("sidebar-foreground", c.sidebar_foreground),
        ("sidebar-primary", c.sidebar_primary),
        ("sidebar-primary-foreground", c.sidebar_primary_foreground),
        ("sidebar-accent", c.sidebar_accent),
        ("sidebar-accent-foreground", c.sidebar_accent_foreground),
        ("sidebar-border", c.sidebar_border),
        ("sidebar-ring", c.sidebar_ring),
    ]
}

/// A box, from the corner of the case's root.
type Place = [f64; 4];

/// A rectangle as painted: its place in the window, fill, corner, border and its color.
struct Painted {
    place: Place,
    fill: Hsla,
    /// From the top left one, clockwise.
    radii: [f64; 4],
    /// From the top one, clockwise.
    borders: [f64; 4],
    border_color: Hsla,
    /// The part of the window it was painted in.
    within: Place,
}

/// What a window shows, to be asked about its parts by name.
struct Drawn<'a> {
    cx: &'a mut VisualTestContext,
    painted: Vec<Painted>,
    root: (f64, f64),
}

/// The components whose edge goes into the ground where more is hidden.
const FADES: [&str; 3] = ["attachment", "code-block", "message-scroller"];

impl<'a> Drawn<'a> {
    /// `fades`: a strip of two colors may be there, with which a list goes into the ground.
    fn new(cx: &'a mut VisualTestContext, root: &str, fades: bool) -> Self {
        let painted = cx.update(|window, _| {
            let scale = f64::from(window.scale_factor());
            let place = |bounds: Bounds<ScaledPixels>| {
                [
                    bounds.origin.x,
                    bounds.origin.y,
                    bounds.size.width,
                    bounds.size.height,
                ]
                .map(|length| f64::from(length.as_f32()) / scale)
            };
            window
                .painted_quads()
                .iter()
                .map(|quad| Painted {
                    place: place(quad.bounds),
                    within: place(quad.content_mask.bounds),
                    fill: quad.background.as_solid().unwrap_or_else(|| {
                        assert!(fades, "the kit fills with one color");
                        gpui_kit::transparent_black()
                    }),
                    radii: [
                        quad.corner_radii.top_left,
                        quad.corner_radii.top_right,
                        quad.corner_radii.bottom_right,
                        quad.corner_radii.bottom_left,
                    ]
                    .map(|corner| f64::from(corner.as_f32()) / scale),
                    borders: [
                        quad.border_widths.top,
                        quad.border_widths.right,
                        quad.border_widths.bottom,
                        quad.border_widths.left,
                    ]
                    .map(|width| f64::from(width.as_f32()) / scale),
                    border_color: quad.border_color,
                })
                .collect()
        });
        let mut drawn = Self {
            cx,
            painted,
            root: (0., 0.),
        };
        let place = drawn.place(root).unwrap_or_else(|| panic!("no {root}"));
        drawn.root = (place[0], place[1]);
        drawn
    }

    fn place(&mut self, name: &str) -> Option<Place> {
        // GPUI's test window takes names that live as long as the program, as a test does.
        let bounds = self.cx.debug_bounds(name.to_owned().leak())?;
        Some([
            f64::from(bounds.left().as_f32()) - self.root.0,
            f64::from(bounds.top().as_f32()) - self.root.1,
            f64::from(bounds.size.width.as_f32()),
            f64::from(bounds.size.height.as_f32()),
        ])
    }

    /// The rectangles painted exactly there. GPUI cuts one with round corners into strips, and
    /// each of them says the whole.
    fn painted_at(&self, place: Place) -> impl Iterator<Item = &Painted> {
        let (x, y) = self.root;
        self.painted.iter().filter(move |painted| {
            let [left, top, width, height] = painted.place;
            near([left - x, top - y, width, height], place, NEAR)
        })
    }

    /// A measured color as it is seen over the page.
    fn over_page(&mut self, measured: &Value) -> Value {
        let page = channels(self.cx.update(|_, cx| tokens::colors(cx).background));
        let measured = numbers(measured);
        let part = measured[3];
        let seen = [0, 1, 2].map(|ix| measured[ix] * part + page[ix] * (1. - part));
        serde_json::json!([seen[0], seen[1], seen[2], 1.])
    }

    /// Everything that is not as measured, a line each.
    fn compare(
        &mut self,
        case: &str,
        name: &str,
        parts: &serde_json::Map<String, Value>,
        icons: &[Hsla],
    ) -> Vec<String> {
        let part = &parts[name];
        if part["icon"] == true && name.ends_with("-own-icon") {
            return self.compare_own_icon(case, name, part, icons);
        }
        if part["arrow"] == true {
            // It is a path, and leaves no rectangle: `the_arrow_is_the_originals`.
            return Vec::new();
        }
        if part["words"] == true {
            return self.compare_words(case, part);
        }
        let measured = place_of(part);
        if drawn_inside(name) {
            // The kit draws it by itself, and gives it no name to find it by.
            let mut part = part.clone();
            if faded_with_its_ground(case, name) {
                for key in ["fill", "border_color"] {
                    if part[key].is_array() {
                        part[key] = self.over_page(&part[key]);
                    }
                }
            }
            return self.compare_surface(case, measured, name, &part, parts);
        }
        let shown = match name {
            "active-line" => "tab-line",
            "input" if case.starts_with("command") => "command-input",
            "close" if self.place("close").is_none() => "dialog-close",
            _ => name,
        };
        let Some(place) = self.place(shown) else {
            return vec!["is not drawn".into()];
        };
        let mut wrong = Vec::new();
        if !near(place, measured, NEAR) {
            wrong.push(format!("is at {place:.2?}, and shadcn's at {measured:?}"));
        }
        if part["text"] == true || part["icon"] == true {
            let ink: Vec<_> = self.painted_at(place).map(|p| p.fill).collect();
            // `disabled:opacity-50` is of the button with its words: over a full fill the kit
            // paints them as they are seen, half of them and half of the page.
            let wanted = if faded_with_its_ground(case, name) {
                self.over_page(&part["color"])
            } else {
                part["color"].clone()
            };
            // `opacity-0`: words that are there and not seen.
            let unseen = wanted.is_null() && ink.iter().all(|ink| ink.a == 0.);
            // And those that a folded sidebar's button cuts off whole.
            let cut = case.starts_with("sidebar") && case.ends_with("icons");
            let unseen = unseen || cut && name == "button-text" && ink.is_empty();
            if !unseen && !ink.iter().any(|ink| same_color(&wanted, *ink)) {
                wrong.push(format!(
                    "is in the color {:.3?}, and shadcn's in {}",
                    ink.iter().map(|ink| channels(*ink)).collect::<Vec<_>>(),
                    wanted
                ));
            }
        }
        if part["text"] == true {
            let [size, line, weight] =
                ["size", "line", "weight"].map(|key| short(number(&part[key])));
            if self
                .place(&cases::text_name(name, size, line, weight))
                .is_none()
            {
                wrong.push(format!("is not in {size}/{line} {weight}"));
            }
        }
        if part["text"] != true && part["icon"] != true {
            wrong.extend(self.compare_surface(case, place, name, part, parts));
        }
        wrong
    }

    /// The words of a field, which it paints by itself: they start and end where the browser's
    /// do, and the middle of their first line is where the browser's is. How high the browser says
    /// the text of an `<input>` is depends on its own idea of a line.
    fn compare_words(&mut self, case: &str, part: &Value) -> Vec<String> {
        let place = if case.starts_with("native-select") {
            self.cx.debug_bounds("native-select-words")
        } else {
            self.cx.update(|_, cx| cx.global::<cases::Words>().0)
        };
        let place = place.expect("the text was laid out");
        let near = |a: Pixels, from: f64, b: f64| (f64::from(a.as_f32()) - from - b).abs() <= NEAR;
        let [x, y, width, height] = place_of(part);
        let line = number(&part["line"]);
        // Many lines start at the top, and one stands in the middle.
        let middle = if height > 2. * line {
            line / 2.
        } else {
            height / 2.
        };
        let first = place.top() + px(short(line / 2.));
        if near(place.left(), self.root.0, x)
            && near(place.right(), self.root.0, x + width)
            && near(first, self.root.1, y + middle)
        {
            return Vec::new();
        }
        vec![format!(
            "are at {place:?} of a window with the case at {:?}, and shadcn's at {:?}",
            self.root,
            place_of(part)
        )]
    }

    fn compare_surface(
        &self,
        case: &str,
        place: Place,
        name: &str,
        part: &Value,
        parts: &serde_json::Map<String, Value>,
    ) -> Vec<String> {
        if place[2] == 0. || place[3] == 0. {
            // Nothing of it is seen, whatever color it has.
            return Vec::new();
        }
        let mut wrong = Vec::new();
        // Another part in the very same place: what is painted there may be its own.
        let here = place_of(part);
        let others: Vec<_> = parts
            .iter()
            .filter(|(other, part)| *other != name && near(place_of(part), here, NEAR))
            .map(|(_, part)| part)
            .collect();
        let anothers = |color: Hsla| {
            others.iter().any(|other| {
                ["fill", "color", "border_color"]
                    .iter()
                    .any(|key| other[*key].is_array() && same_color(&other[*key], color))
            })
        };
        let painted: Vec<_> = self.painted_at(place).collect();
        let measured_borders = borders_of(part);
        // `bg-clip-padding`: the fill ends where the border starts.
        let within = if part["inside"] == true {
            measured_borders
        } else {
            [0.; 4]
        };
        let ground: Vec<_> = self.painted_at(inset(place, within)).collect();
        let fills: Vec<_> = ground.iter().filter(|p| p.fill.a > 0.).collect();
        if part["fill"].is_null() {
            wrong.extend(
                fills
                    .iter()
                    .filter(|p| !anothers(p.fill))
                    // The line at one side of a box with square corners is a fill cut to it.
                    .filter(|p| {
                        !(part["border_color"].is_array()
                            && same_color(&part["border_color"], p.fill)
                            && self.painted_in_strips(
                                place,
                                measured_borders,
                                &part["border_color"],
                            ))
                    })
                    .map(|p| format!("is filled with {:.3?}", channels(p.fill))),
            );
        } else {
            if !fills.iter().any(|p| same_color(&part["fill"], p.fill)) {
                wrong.push(format!(
                    "is filled with {:.3?}, and shadcn's with {}",
                    fills.iter().map(|p| channels(p.fill)).collect::<Vec<_>>(),
                    part["fill"]
                ));
            }
            let by = within.into_iter().fold(0., f64::max);
            let radii = radii_of(part).map(|radius| (radius - by).max(0.));
            if !fills.iter().any(|p| near(p.radii, radii, NEAR)) {
                let drawn: Vec<_> = fills.iter().map(|p| p.radii).collect();
                wrong.push(format!(
                    "has the corners {drawn:.2?}, and shadcn's {radii:.2?}"
                ));
            }
        }
        let layers = part["shadow"].as_array().into_iter().flatten();
        let ring = layers.filter(|layer| is_ring(case, layer));
        let lines: Vec<_> = ring
            .map(|ring| (&ring["spread"], &ring["color"]))
            .chain(
                part["outline"]
                    .as_object()
                    .map(|outline| (&outline["width"], &outline["color"])),
            )
            .collect();
        for (width, color) in lines {
            let by = number(width);
            let radii = radii_of(part).map(|radius| if radius > 0. { radius + by } else { 0. });
            let drawn = self.painted_at(inset(place, [-by; 4])).any(|p| {
                near(p.borders, [by; 4], NEAR)
                    && same_color(color, p.border_color)
                    && near(p.radii, radii, NEAR)
            }) || radii == [0.; 4] && self.painted_at_its_sides(place, by, color);
            if !drawn {
                wrong.push(format!("has no ring {by} px wide of {color} around it"));
            }
        }
        let borders: Vec<_> = painted
            .iter()
            .filter(|p| p.borders != [0.; 4] && p.border_color.a > 0.)
            .collect();
        if part["border_color"].is_null() || number(&part["border"]) == 0. {
            wrong.extend(
                borders
                    .iter()
                    .filter(|p| !anothers(p.border_color))
                    .take(1)
                    .map(|p| format!("has a border {:.3?}", channels(p.border_color))),
            );
        } else if case.ends_with("/disabled") && part["border_color"] == part["fill"] {
            // Faded as one (`disabled:opacity-50`): a border over the fill it lies on would show twice.
            wrong.extend(borders.iter().take(1).map(|p| {
                format!(
                    "has a border over its fill {:.3?}",
                    channels(p.border_color)
                )
            }));
        } else if !borders.last().is_some_and(|p| {
            // The last one painted is the one that is seen.
            near(p.borders, measured_borders, NEAR)
                && same_color(&part["border_color"], p.border_color)
        }) && !self.painted_in_strips(place, measured_borders, &part["border_color"])
        {
            wrong.push(format!(
                "has the border {:.3?}, and shadcn's {:?} px of {}",
                borders
                    .iter()
                    .map(|p| (p.borders, channels(p.border_color)))
                    .collect::<Vec<_>>(),
                measured_borders,
                part["border_color"]
            ));
        }
        wrong
    }

    /// GPUI fills the border of a box with square corners with its color, a strip for each side.
    fn painted_in_strips(&self, place: Place, borders: [f64; 4], color: &Value) -> bool {
        let [x, y, width, height] = place;
        let [top, right, bottom, left] = borders;
        let strips = [
            (top, [x, y, width, top]),
            (bottom, [x, y + height - bottom, width, bottom]),
            // Between the two.
            (left, [x, y + top, left, height - top - bottom]),
            (
                right,
                [x + width - right, y + top, right, height - top - bottom],
            ),
        ];
        strips
            .into_iter()
            .filter(|(by, _)| *by > 0.)
            .all(|(_, strip)| {
                self.painted_at(place).any(|p| {
                    let [left, top, width, height] = p.within;
                    let within = [left - self.root.0, top - self.root.1, width, height];
                    same_color(color, p.fill) && near(within, strip, NEAR)
                })
            })
    }

    /// The ring of the line between two panels: a strip at each side of it. What it has over and
    /// under the line is cut off with the group, as the original's is.
    fn painted_at_its_sides(&self, place: Place, by: f64, color: &Value) -> bool {
        let [x, y, width, height] = place;
        [[x - by, y, by, height], [x + width, y, by, height]]
            .into_iter()
            .all(|strip| {
                self.painted_at(inset(place, [-by; 4])).any(|p| {
                    let [left, top, width, height] = p.within;
                    let within = [left - self.root.0, top - self.root.1, width, height];
                    same_color(color, p.fill) && near(within, strip, NEAR)
                })
            })
    }

    /// An icon that a component adds by itself: a tick, an arrow, a magnifier. An SVG leaves no
    /// rectangle, so the kit's icon says in its name what it shows and in which color.
    fn compare_own_icon(
        &mut self,
        case: &str,
        name: &str,
        part: &Value,
        icons: &[Hsla],
    ) -> Vec<String> {
        let measured = place_of(part);
        if measured[2] == 0. {
            // The key took its place, and that is measured.
            return Vec::new();
        }
        let wanted = if faded_with_its_ground(case, name) {
            self.over_page(&part["color"])
        } else {
            part["color"].clone()
        };
        let mut wanted = wanted;
        let fades_whole = [
            "input-group/disabled",
            "select/disabled",
            "accordion/disabled",
            "input-otp/disabled",
            "native-select/disabled",
            "toggle-group/disabled",
        ];
        let is_off =
            case == "calendar/today" || case.starts_with("carousel") && name == "previous-own-icon";
        if is_off || fades_whole.contains(&case) {
            // The icon says its color before the field it is in fades it. The words beside it are
            // painted boxes, and show that it does.
            wanted[3] = (number(&wanted[3]) * 2.).into();
        }
        if case == "attachment/image-uploading" && name == "media-own-icon"
            || name == "pending-icon-own-icon"
        {
            // The same, with `opacity-60`.
            wanted[3] = (number(&wanted[3]) / 0.6).into();
        }
        if name == "combobox-chip-remove-own-icon" {
            wanted[3] = (number(&wanted[3]) * 2.).into();
        }
        if case == "combobox/disabled" {
            // Both the field and the button in it fade it.
            wanted[3] = (number(&wanted[3]) * 4.).into();
        }
        let icon = match name {
            "combobox-trigger-own-icon" => IconName::ChevronDown,
            "button-own-icon" if case.starts_with("combobox") => IconName::ChevronDown,
            "rest-own-icon" | "disabled-own-icon" if case.starts_with("navigation-menu") => {
                IconName::ChevronDown
            }
            "input-group-clear-own-icon"
            | "sheet-close-own-icon"
            | "combobox-chip-remove-own-icon" => IconName::X,
            "toggle-own-icon" => IconName::PanelLeft,
            "button-own-icon" if case.starts_with("sidebar") => IconName::File,
            "link-own-icon" | "small-action-own-icon" => IconName::Copy,
            // One of a kind each, so that the name of an icon finds the one that is meant.
            "group-action-own-icon" => IconName::Search,
            "md-own-icon" => IconName::Info,
            "input-frame-own-icon" => IconName::Search,
            "start-own-icon" if case.starts_with("input-group") => IconName::Search,
            "square-own-icon" | "small-square-own-icon" if case.starts_with("input-group") => {
                IconName::Copy
            }
            "button-own-icon" | "small-own-icon" if case.starts_with("input-group") => {
                IconName::File
            }
            "rest-own-icon" | "small-own-icon" if case.starts_with("select") => {
                IconName::ChevronDown
            }
            "rest-own-icon" if case.starts_with("trace") => IconName::ChevronRight,
            "separator-own-icon" if case.starts_with("input-otp") => IconName::Minus,
            "separator-own-icon" => IconName::ChevronRight,
            "open-own-icon" => IconName::ChevronUp,
            "closed-own-icon" => IconName::ChevronDown,
            "rest-own-icon" if case.starts_with("native-select") => IconName::ChevronDown,
            "previous-own-icon" | "calendar-previous-own-icon" => IconName::ChevronLeft,
            "next-own-icon" | "calendar-next-own-icon" => IconName::ChevronRight,
            "calendar-months-own-icon" | "calendar-years-own-icon" => IconName::ChevronDown,
            "first-own-icon" | "rest-own-icon" if case.starts_with("toggle-group") => {
                IconName::File
            }
            "last-own-icon" => IconName::Copy,
            "ellipsis-own-icon" => IconName::Ellipsis,
            "button-own-icon" if case == "message-scroller" => IconName::ArrowDown,
            "action-own-icon" | "copy-own-icon" => IconName::Copy,
            "icon-own-icon" if case.starts_with("marker") => IconName::File,
            "running-icon-own-icon" => IconName::Search,
            "pending-icon-own-icon" | "inner-icon-own-icon" => IconName::Copy,
            name if name.ends_with("-icon-own-icon")
                && !["checkbox-icon-own-icon", "sonner-icon-own-icon"].contains(&name) =>
            {
                IconName::File
            }
            "sub-own-icon" => IconName::ChevronRight,
            "close-own-icon" => IconName::X,
            _ if case.starts_with("chart/") => IconName::TrendingUp,
            "end-own-icon" => IconName::Copy,
            "square-own-icon" if case.starts_with("toggle") => IconName::Search,
            "start-own-icon"
            | "square-own-icon"
            | "media-own-icon"
            | "words-own-icon"
            | "alert-own-icon"
            | "icon-key-own-icon"
            | "badge-own-icon"
            | "count-icon-own-icon" => IconName::File,
            "wheel-own-icon" => IconName::LoaderCircle,
            "icon-own-icon" | "sonner-icon-own-icon" => match case.split('/').nth(1) {
                Some("success") => IconName::CircleCheck,
                Some("info") => IconName::Info,
                Some("warning") => IconName::TriangleAlert,
                Some("error") => IconName::OctagonX,
                _ => IconName::LoaderCircle,
            },
            _ => IconName::Check,
        };
        let path = icon.path();
        let mut places = Vec::new();
        for color in icons {
            let is_it = if wanted.is_null() {
                color.a == 0.
            } else {
                same_color(&wanted, *color)
            };
            if is_it {
                let shown = u32::from(Rgba::from(*color));
                places.extend(self.place(&format!("icon {path} #{shown:08x}")));
            }
        }
        if places.is_empty() {
            return vec![format!("is not drawn in the color {wanted}")];
        }
        if places.iter().any(|place| near(*place, measured, NEAR)) {
            return Vec::new();
        }
        vec![format!("is at {places:.2?}, and shadcn's at {measured:?}")]
    }
}

/// A length of a browser as GPUI has it.
fn short(length: f64) -> f32 {
    // At most a few hundred pixels, in quarters.
    #[allow(clippy::cast_possible_truncation)]
    let length = length as f32;
    length
}

fn number(value: &Value) -> f64 {
    value.as_f64().expect("a number")
}

/// `ring-3`: the keyboard's focus, `ring-2`: an avatar's in a group, and `ring-1`: around a button
/// over code, a file and the line between two panels with the focus. The kit draws them as lines.
fn is_ring(case: &str, layer: &Value) -> bool {
    let thin = ["code-block", "attachment", "resizable"]
        .iter()
        .any(|component| case.starts_with(component));
    let by = number(&layer["spread"]);
    (thin && by == 1. || [2., 3.].contains(&by)) && number(&layer["blur"]) == 0.
}

/// `ring-0`: nothing to see.
fn is_nothing(layer: &Value) -> bool {
    ["x", "y", "blur", "spread"]
        .iter()
        .all(|key| number(&layer[*key]) == 0.)
}

/// What `measure.cjs` finds inside a component by its slot.
fn drawn_inside(name: &str) -> bool {
    [
        "-thumb",
        "-thumb-end",
        "-caret",
        "-grip",
        "-dot",
        "-track",
        "-bar",
        "-edge",
        "-box",
        "on-key",
        "rest-key",
        "-inside",
        "area-view",
        // The ground under the end of a range goes on from it: `calendar-start`, `calendar-end`.
        "09-line",
        "14-line",
        "20-line",
        "across",
        "marker-line",
    ]
    .iter()
    .any(|inside| name.ends_with(inside))
}

/// What stands on a full fill that is faded with it (`disabled:opacity-50` is of both): the kit
/// paints it as it is seen, half of it and half of the page.
fn faded_with_its_ground(case: &str, name: &str) -> bool {
    match case {
        "button/disabled" => name == "default-text",
        "checkbox/disabled" => name == "on-own-icon",
        "switch/disabled" => name.ends_with("-thumb"),
        "radio-group/disabled" => name.ends_with("-dot"),
        "slider/disabled" => name.ends_with("-thumb") || name.ends_with("-bar"),
        _ => false,
    }
}

/// `opacity-50` on a measured part.
fn fade(part: &mut Value) {
    for key in ["fill", "border_color", "color"] {
        if let Some(alpha) = part[key].get_mut(3) {
            *alpha = (number(alpha) / 2.).into();
        }
    }
}

/// How wide a part's border is at the top, the right, the bottom and the left.
fn borders_of(part: &Value) -> [f64; 4] {
    match &part["borders"] {
        Value::Null => [number(&part["border"]); 4],
        all => numbers(all).try_into().expect("four sides"),
    }
}

/// A part's corners, from the top left one: none is rounder than half its shorter side.
fn radii_of(part: &Value) -> [f64; 4] {
    let [.., width, height] = place_of(part);
    let roundest = width.min(height) / 2.;
    let radii = match &part["radii"] {
        Value::Null => [number(&part["radius"]); 4],
        all => numbers(all).try_into().expect("four corners"),
    };
    radii.map(|radius: f64| radius.min(roundest))
}

fn near(a: [f64; 4], b: [f64; 4], by: f64) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by)
}

/// The place without `by` px at the top, the right, the bottom and the left.
fn inset(place: Place, by: [f64; 4]) -> Place {
    let [x, y, width, height] = place;
    let [top, right, bottom, left] = by;
    [
        x + left,
        y + top,
        width - left - right,
        height - top - bottom,
    ]
}

pub fn place_of(part: &Value) -> Place {
    numbers(&part["box"]).try_into().expect("four numbers")
}

/// Every color an icon of the kit may have: the theme's, whole, at a half, unseen, and mixed with
/// the page.
fn icon_colors(cx: &mut VisualTestContext) -> Vec<Hsla> {
    let named = cx.update(|_, cx| color_names(tokens::colors(cx)));
    let page = Rgba::from(named[0].1);
    let half = |color: Hsla| {
        let color = Rgba::from(color);
        let mix = |a: f32, b: f32| a + (b - a) * 0.5;
        Hsla::from(Rgba {
            r: mix(color.r, page.r),
            g: mix(color.g, page.g),
            b: mix(color.b, page.b),
            a: mix(color.a, page.a),
        })
    };
    named
        .iter()
        .flat_map(|(_, color)| [*color, color.opacity(0.5), color.opacity(0.), half(*color)])
        .collect()
}

/// What of a case is checked with a menu that is open, not with its parts
/// ([`a_live_menu_stands_as_shadcns`]), or with a select's (`select.rs`).
fn stands_beside(name: &str) -> bool {
    name.starts_with("trigger") || name.starts_with("sub-content") || name.starts_with("sub-item")
}

/// Which case a window shows, and how wide its submenu is.
pub type Shown = Rc<RefCell<Option<(String, Pixels)>>>;

/// A window as the browser's was, that shows one case after another ([`show_case`]).
pub fn stage(cx: &mut TestAppContext) -> (&mut VisualTestContext, Shown) {
    let shown = Shown::default();
    let window = show(cx, {
        let shown = shown.clone();
        move |_, cx| {
            let shown = shown.borrow();
            let case = shown.as_ref().and_then(|(name, width)| {
                if name.ends_with("/sub-content") {
                    Some(cases::submenu(*width, Ink::Boxes))
                } else {
                    cases::draw(name, Ink::Boxes, cx)
                }
            });
            div()
                .absolute()
                .top(px(20.))
                .left(px(20.))
                .flex()
                .flex_col()
                .w(px(cases::ROOM.0))
                // `body` has `text-foreground text-sm` of the page, 14 px in lines of 21.
                .text_size(px(14.))
                .line_height(px(21.))
                .text_color(tokens::colors(cx).foreground)
                .children(case)
                .into_any_element()
        }
    });
    // As large as the browser's, with room around what stands along its edges.
    window.simulate_resize(size(px(900.), px(700.)));
    // GPUI rounds every length to the screen's pixels, and at 14 px to a rem they are quarters, and lines of text eighths:
    // on such a screen each number is what the kit says, and not what a row of them adds up to.
    window.simulate_scale_factor_change(8.);
    (window, shown)
}

#[gpui_kit::test]
fn every_component_is_the_original(cx: &mut TestAppContext) {
    let nova = nova();
    let (window, shown) = stage(cx);
    let mut wrong = Vec::new();
    for look in LOOKS {
        window.update(|_, cx| set_look(look, cx));
        let icons = icon_colors(window);
        for (case, measured) in object(&nova["cases"]) {
            let mut parts = object(&measured[look]).clone();
            if case == "radio-group/disabled" {
                // shadcn's own class does not reach it (`exceptions.txt`).
                parts.values_mut().for_each(fade);
            }
            if let Some(name) = parts.get_mut("disabled-text")
                && case == "navigation-menu"
            {
                // The same: Base UI says it with another attribute.
                fade(name);
            }
            if let Some(line) = parts.get_mut("separator")
                && case.starts_with("sidebar")
            {
                // `mx-2 w-auto` loses to the line's own `w-full`, so the original's sticks out over
                // the page by its two margins (`exceptions.txt`).
                line["box"][2] = (number(&line["box"][2]) - 14.).into();
            }
            if case.starts_with("chart/") && case.ends_with("dashed") {
                // `border-[1.5px]` is a line of 1 px on the browser's screen of one pixel to a px,
                // and of 1.5 on a finer one, as here.
                for (name, part) in &mut parts {
                    if name.starts_with("chart-tooltip-indicator") {
                        part["box"][2] = 3.into();
                        // Its dashes are quads of their own: `dashes_stand_one_under_another`.
                        part["border"] = 0.into();
                        part["border_color"] = Value::Null;
                    } else if name.ends_with("-text") {
                        part["box"][0] = (number(&part["box"][0]) + 1.).into();
                    }
                }
            }
            let parts = &parts;
            if case.starts_with("toast/stack") {
                // It is alive: `the_stack_is_shadcns`.
                continue;
            }
            let draws = window.update(|_, cx| cases::draw(case, Ink::Boxes, cx).is_some());
            assert!(
                draws,
                "{case} is measured, and the kit has no such component"
            );
            show_case(window, &shown, case, px(0.));
            let root = ["root", "content", "dialog", "command", "tabs", "buttons"]
                .into_iter()
                .find(|root| {
                    parts
                        .get(*root)
                        .is_some_and(|part| place_of(part)[..2] == [0., 0.])
                })
                .expect("a case has a root");
            let mut drawn = Drawn::new(
                window,
                root,
                FADES.iter().any(|name| case.starts_with(name)),
            );
            for name in parts.keys().filter(|name| !stands_beside(name)) {
                // The kit's field has no name of its own; its words are compared.
                if case.starts_with("combobox") && name == "field" {
                    continue;
                }
                // A closed sidebar stands beyond the edge of the window, where GPUI paints nothing.
                if case == "sidebar/inset-closed" && name == "sidebar-inner" {
                    continue;
                }
                // Two names of a bar, each with its arrow: so too as with the ticks below.
                if case == "navigation-menu" && name == "rest-own-icon" {
                    continue;
                }
                // The third file of a row is scrolled to: nothing of it is painted.
                if case == "attachment/group" && name.starts_with("three") {
                    continue;
                }
                // Two ticks in one menu: the kit's name finds the last, and each has a case where
                // it is alone.
                if name == "checkbox-own-icon" && parts.contains_key("radio-own-icon") {
                    continue;
                }
                // A calendar's two choices and a legend's two names, each with its icon: so too.
                if name == "calendar-months-own-icon" || name == "chart-legend-own-icon" {
                    continue;
                }
                // What a carousel does not show yet is not painted. Its place is compared.
                if case.starts_with("carousel")
                    && (name == "three-text" || name == "two-text" && case != "carousel/half")
                {
                    let place = drawn.place(name).expect("the slide's words");
                    let measured = place_of(&parts[name]);
                    if !near(place, measured, NEAR) {
                        wrong.push(format!("{case} ({look}): {name} is at {place:?}"));
                    }
                    continue;
                }
                // Two arrows in one column: so too.
                if name == "rest-own-icon" && parts.contains_key("small-own-icon") {
                    continue;
                }
                for what in drawn.compare(case, name, parts, &icons) {
                    wrong.push(format!("{case} ({look}): {name} {what}"));
                }
            }

            // The submenu is a surface of its own.
            let Some(sub) = parts.get("sub-content") else {
                continue;
            };
            let [x, y, width, _] = place_of(sub);
            let width = px(short(width));
            show_case(window, &shown, &format!("{case}/sub-content"), width);
            let mut drawn = Drawn::new(window, "sub-content", false);
            let names = ["sub-content", "sub-item", "sub-item-text"];
            let own = names.map(|name| {
                let mut part = parts[name].clone();
                let place = place_of(&part);
                part["box"] = serde_json::json!([place[0] - x, place[1] - y, place[2], place[3]]);
                (name.to_owned(), part)
            });
            let own = own.into_iter().collect();
            for name in names {
                for what in drawn.compare(case, name, &own, &icons) {
                    wrong.push(format!("{case} ({look}): {name} {what}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Draws a case in the state its name says: under the pointer, with the keyboard's focus.
pub fn show_case(
    window: &mut VisualTestContext,
    shown: &RefCell<Option<(String, Pixels)>>,
    case: &str,
    width: Pixels,
) {
    *shown.borrow_mut() = Some((case.to_owned(), width));
    window.simulate_mouse_move(point(px(899.), px(699.)), None, Modifiers::default());
    window.update(|window, cx| {
        window.blur(cx);
        window.refresh();
    });
    window.run_until_parked();
    if case.starts_with("chart/") {
        act_on_chart(window, case);
    } else if case.ends_with("hover") {
        let rest = match case {
            "calendar/hover" => "calendar-day 2026-01-07",
            "calendar/selected-hover" => "calendar-day 2026-01-20",
            "calendar/range-hover" => "calendar-day 2026-01-12",
            _ => "rest",
        };
        let rest = window.debug_bounds(rest).expect("what is at rest");
        window.simulate_mouse_move(rest.center(), None, Modifiers::default());
    }
    if case == "calendar/keyboard" {
        // Tab comes to the day last, and keys lead away from it and back.
        window.update(|window, cx| {
            window.blur(cx);
            window.focus_prev(cx);
        });
        window.run_until_parked();
        window.simulate_keystrokes("left right");
    }
    if case.ends_with("focus") {
        // The ring is for the keyboard: a key comes first.
        window.simulate_keystrokes("tab");
        window.update(|window, cx| window.focus_next(cx));
    }
    window.run_until_parked();
}

/// What the hand does in the original's case (`act` in `shadcn/app/src/charts.tsx`).
fn act_on_chart(window: &mut VisualTestContext, case: &str) {
    if case == "chart/area-keyboard" {
        window.update(|window, cx| window.focus_next(cx));
        window.run_until_parked();
        window.simulate_keystrokes("right right");
    }
    let Some(at) = cases::charts::pointer(case) else {
        return;
    };
    let root = window.debug_bounds("root").expect("the chart is drawn");
    let at = root.origin + point(px(at[0]), px(at[1]));
    window.simulate_mouse_move(at, None, Modifiers::default());
}

#[gpui_kit::test]
fn the_colors_are_the_originals(cx: &mut TestAppContext) {
    let nova = nova();
    let window = show(cx, |_, _| div().into_any_element());
    let mut wrong = Vec::new();
    for look in LOOKS {
        window.update(|_, cx| set_look(look, cx));
        let measured = object(&nova["tokens"][look]);
        let names = window.update(|_, cx| color_names(tokens::colors(cx)));
        assert_eq!(measured.len(), names.len(), "shadcn has other colors");
        for (name, color) in names {
            if !same_color(&measured[name], color) {
                wrong.push(format!(
                    "{name} ({look}) is {:.3?}, and shadcn's {}",
                    channels(color),
                    measured[name]
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// GPUI's test window does not give out the shadows it painted, so what the kit paints them from
/// is compared: `elevation` and `shadow_sm`.
#[gpui_kit::test]
fn the_shadows_are_the_originals(cx: &mut TestAppContext) {
    let nova = nova();
    let window = show(cx, |_, _| div().into_any_element());
    let mut wrong = Vec::new();
    let mut seen = 0;
    for look in LOOKS {
        window.update(|_, cx| set_look(look, cx));
        for (case, measured) in object(&nova["cases"]) {
            for (name, part) in object(&measured[look]) {
                let mut layers = part["shadow"].as_array().cloned().unwrap_or_default();
                layers.retain(|layer| !is_ring(case, layer) && !is_nothing(layer));
                if layers.is_empty() {
                    continue;
                }
                seen += 1;
                let kit = window.update(|_, cx| kits_shadow(case, name, cx));
                if !same_shadow(&layers, &kit) {
                    wrong.push(format!(
                        "{case} ({look}): {name} has the shadow {kit:?}, and shadcn's {layers:?}"
                    ));
                }
            }
        }
    }
    assert!(seen > 0, "nova.json has shadows");
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

fn kits_shadow(case: &str, name: &str, cx: &App) -> Vec<BoxShadow> {
    match name {
        "content" | "second" | "third" if case.starts_with("toast") => tokens::shadow_lg(),
        "content" if case.starts_with("sheet") => tokens::shadow_lg(),
        "content" if case.starts_with("sonner") => tokens::shadow_of_sonner(),
        "content" if case.starts_with("navigation-menu") => {
            let mut shadow = tokens::elevation(Elevation::Ring, cx);
            shadow.extend(tokens::shadow_sm());
            shadow
        }
        "sidebar-inner" => {
            let mut shadow = vec![tokens::ring(1., tokens::colors(cx).sidebar_border)];
            shadow.extend(tokens::shadow_sm());
            shadow
        }
        "chart-tooltip" => tokens::shadow_xl(),
        "page" => tokens::shadow_sm(),
        "outline" => vec![tokens::ring(1., tokens::colors(cx).sidebar_border)],
        "rest" if case == "sidebar/outline-hover" => {
            vec![tokens::ring(1., tokens::colors(cx).sidebar_accent)]
        }
        "content" if case.contains("dialog") => tokens::elevation(Elevation::Ring, cx),
        "content" => tokens::elevation(Elevation::Md, cx),
        "sub-content" => tokens::elevation(Elevation::Lg, cx),
        "dialog" | "card" => tokens::elevation(Elevation::Ring, cx),
        "active" => tokens::shadow_sm(),
        _ => Vec::new(),
    }
}

/// The same layers, in any order: CSS counts twice the deviation that GPUI takes for a blur.
fn same_shadow(measured: &[Value], kit: &[BoxShadow]) -> bool {
    let is = |layer: &Value, kit: &BoxShadow| {
        let of = |key: &str| number(&layer[key]);
        let near = |a: f64, b: Pixels| (a - f64::from(b.as_f32())).abs() <= NEAR;
        near(of("x"), kit.offset.x)
            && near(of("y"), kit.offset.y)
            && near(of("blur") / 2., kit.blur_radius)
            && near(of("spread"), kit.spread_radius)
            && same_color(&layer["color"], kit.color)
    };
    measured.len() == kit.len()
        && measured
            .iter()
            .all(|layer| kit.iter().any(|kit| is(layer, kit)))
}

#[test]
fn the_motion_is_the_originals() {
    let nova = nova();
    let (mut seen, mut lit, mut pulses) = (0, 0, 0);
    for (case, measured) in object(&nova["cases"]) {
        for (name, part) in object(&measured["dark"]) {
            // The light over the title of what is not done.
            if !part["shimmer"].is_null() {
                let pass = glint_kit::shimmer::PASS.as_secs_f64();
                assert!(
                    (number(&part["shimmer"]) - pass).abs() < 1e-3,
                    "{case}: {name}"
                );
                lit += 1;
            }
            // What is on its way, and the caret of a code.
            if !part["pulse"].is_null() {
                let kits = if case.ends_with("skeleton") {
                    glint_kit::skeleton::PULSE
                } else {
                    glint_kit::input_otp::CARET_BLINK
                };
                let time = number(&part["pulse"]);
                assert!((time - kits.as_secs_f64()).abs() < 1e-3, "{case}: {name}");
                pulses += 1;
            }
            let Some(motion) = part["motion"].as_object() else {
                continue;
            };
            seen += 1;
            let time = number(&motion["seconds"]);
            let tooltip = case.starts_with("tooltip") || case == "kbd/tooltip";
            let kits = if tooltip {
                tokens::ENTER_TOOLTIP
            } else {
                tokens::ENTER
            };
            assert!(
                (time - kits.as_secs_f64()).abs() < 1e-3,
                "{case}: {name} comes in {time} s"
            );
            assert_eq!(motion["opacity"], "0", "{case}: {name} fades in");
            let slide = format!("-{}px", tokens::SLIDE.as_f32());
            let back = format!("{}px", tokens::SLIDE.as_f32());
            let (x, y) = match (case.split('/').next(), name.as_str()) {
                (
                    Some(
                        "dropdown-menu" | "popover" | "hover-card" | "select" | "menubar"
                        | "combobox",
                    ),
                    "content",
                ) => ("0px", slide.as_str()),
                (Some("dialog" | "alert-dialog"), "content") => ("0px", "0px"),
                (Some("kbd"), _) => ("0px", back.as_str()),
                (Some("tooltip"), _) => match case.split('/').nth(1) {
                    None => ("0px", back.as_str()),
                    Some("bottom") => ("0px", slide.as_str()),
                    Some("left") => (back.as_str(), "0px"),
                    _ => (slide.as_str(), "0px"),
                },
                (_, "dialog") => ("0px", "0px"),
                _ => (slide.as_str(), "0px"),
            };
            assert_eq!(motion["x"], x, "{case}: where {name} slides from");
            assert_eq!(motion["y"], y, "{case}: where {name} slides from");
        }
    }
    assert!(seen > 0 && lit > 0 && pulses > 0, "nova.json has motion");
}

/// The names of a menu bar that is alive: as high as shadcn's, and as far apart.
#[gpui_kit::test]
fn the_names_of_a_bar_stand_as_shadcns(cx: &mut TestAppContext) {
    let nova = nova();
    let parts = &nova["cases"]["menubar/names"]["dark"];
    let window = show(cx, |_, _| {
        let name = |name: &'static str| MenubarMenu::new(name, |menu, _, _| menu);
        Menubar::new("bar")
            .debug_selector(|| "root".into())
            .menu(name("One"))
            .menu(name("Second"))
            .menu(name("Last"))
            .into_any_element()
    });
    window.simulate_scale_factor_change(8.);
    window.run_until_parked();
    let mut drawn = Drawn::new(window, "root", false);
    let measured = ["rest", "open", "disabled"].map(|name| place_of(&parts[name]));
    let live = ["menubar One", "menubar Second", "menubar Last"]
        .map(|name| drawn.place(name).expect(name));
    for (at, shadcns) in live.iter().zip(&measured) {
        assert!((at[1] - shadcns[1]).abs() <= NEAR, "{at:?}, {shadcns:?}");
        assert!((at[3] - shadcns[3]).abs() <= NEAR, "{at:?}, {shadcns:?}");
    }
    assert!((live[0][0] - measured[0][0]).abs() <= NEAR, "{live:?}");
    let gaps = |of: &[Place; 3]| [0, 1].map(|ix| of[ix + 1][0] - of[ix][0] - of[ix][2]);
    let [first, second] = gaps(&live);
    let [wanted, _] = gaps(&measured);
    assert!((first - wanted).abs() <= NEAR, "{live:?}");
    assert!((second - wanted).abs() <= NEAR, "{live:?}");
}

/// A menu that is open: its rows are as high and as far apart as the parts are, and it and its
/// submenu stand where shadcn's do.
#[gpui_kit::test]
fn a_live_menu_stands_as_shadcns(cx: &mut TestAppContext) {
    let nova = nova();
    let parts = &nova["cases"]["dropdown-menu"]["dark"];
    let window = show(cx, |_, _| {
        div()
            .absolute()
            .top(px(20.))
            .left(px(20.))
            .child(
                gpui_kit::base::Button::new("trigger")
                    .debug_selector(|| "trigger".into())
                    .w(px(200.))
                    .h(px(28.))
                    .dropdown_menu(|menu, window, cx| {
                        menu.label("Label")
                            .item(PopupMenuItem::new("Item").shortcut("K"))
                            .item(PopupMenuItem::new("Inset"))
                            .separator()
                            .item(PopupMenuItem::new("Destructive").danger())
                            .item(PopupMenuItem::new("Disabled").disabled(true))
                            .item(PopupMenuItem::new("Checkbox").checked(true))
                            .item(PopupMenuItem::new("Unchecked").checked(false))
                            .item(PopupMenuItem::new("Radio").radio(true))
                            .submenu("Sub", window, cx, |menu: PopupMenu, _, _| {
                                menu.item(PopupMenuItem::new("Inside"))
                            })
                            .label("Inset")
                    }),
            )
            .into_any_element()
    });
    window.simulate_resize(size(px(500.), px(500.)));
    window.update(|_, cx| set_look("dark", cx));
    window.run_until_parked();
    let trigger = window.debug_bounds("trigger").expect("a trigger");
    window.simulate_click(trigger.center(), Modifiers::default());
    window.run_until_parked();

    let mut drawn = Drawn::new(window, "menu-label 0", false);
    let top = place_of(&parts["label"])[1];
    for (row, selector, part) in [
        (0, "menu-label 0", "label"),
        (1, "menu-content 1", "item-text"),
        (2, "menu-content 2", "inset-text"),
        (3, "menu-separator 3", "separator"),
        (4, "menu-content 4", "destructive-text"),
        (5, "menu-content 5", "disabled-text"),
        (6, "menu-content 6", "checkbox-text"),
        (7, "menu-content 7", "unchecked-text"),
        (8, "menu-content 8", "radio-text"),
        (9, "menu-content 9", "sub-text"),
        (10, "menu-label 10", "label-inset"),
    ] {
        let [_, y, _, height] = drawn.place(selector).expect(selector);
        let [_, wanted, _, wanted_height] = place_of(&parts[part]);
        assert!(
            (y + top - wanted).abs() <= NEAR && (height - wanted_height).abs() <= NEAR,
            "row {row} is at {:.2}, {height:.2} high, and shadcn's {part} at {wanted}, \
             {wanted_height} high",
            y + top
        );
    }

    // `sideOffset`: from the trigger to the menu, whose first row starts `p-1` lower.
    let from_trigger = drawn.place("trigger").expect("a trigger");
    let gap = -top - (from_trigger[1] + from_trigger[3]);
    let shadcns = place_of(&parts["trigger"]);
    let wanted = -(shadcns[1] + shadcns[3]);
    assert!((gap - wanted).abs() <= NEAR, "{gap} under the trigger");

    // The submenu, from the row that opens it.
    let parts = &nova["cases"]["dropdown-menu/sub-highlighted"]["dark"];
    let row = window.debug_bounds("menu-content 9").expect("a row");
    window.simulate_mouse_move(row.center(), None, Modifiers::default());
    window.run_until_parked();
    let mut drawn = Drawn::new(window, "menu-content 9", false);
    let inside = drawn
        .place("menu-content 0")
        .expect("the submenu's first row");
    let menu_right = drawn.place("menu-label 0").expect("a label");
    let menu_right = menu_right[0] + menu_right[2] + 3.5;
    let wanted_y = place_of(&parts["sub-item-text"])[1] - place_of(&parts["sub-text"])[1];
    let wanted_x = place_of(&parts["sub-item-text"])[0]
        - (place_of(&parts["content"])[0] + place_of(&parts["content"])[2]);
    assert!(
        (inside[1] - wanted_y).abs() <= NEAR,
        "the submenu's row is {:.2} lower than its trigger's, and shadcn's {wanted_y}",
        inside[1]
    );
    assert!(
        (inside[0] - menu_right - wanted_x).abs() <= NEAR,
        "the submenu's words start {:.2} right of the menu, and shadcn's {wanted_x}",
        inside[0] - menu_right
    );
}

#[test]
fn the_original_is_shadcns() {
    let nova = nova();
    assert_eq!(nova["cli"], "shadcn@4.23.1");
    assert_eq!(nova["preset"], "b2BVC6P0i");
    assert_eq!(nova["style"], "base-nova");
    assert_eq!(nova["rem"], 14);
    let files = object(&nova["files"]);
    assert!(
        !files.is_empty(),
        "nova.json names what it was measured from"
    );
    for (file, sum) in files {
        let path = folder().join("registry").join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let found: String = ring::digest::digest(&ring::digest::SHA256, &bytes)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            sum.as_str(),
            Some(found.as_str()),
            "{file} is not the one nova.json was measured from: run measure.cjs again"
        );
    }
    // A component that the kit has was measured from its own file.
    for component in object(&nova["cases"]).keys() {
        let component = component.split('/').next().expect("a name");
        assert!(
            files.contains_key(&format!("{component}.json")),
            "{component} is measured, and its file is not named"
        );
    }
}

/// A component of shadcn's registry, and the source of its file.
fn registry() -> BTreeMap<String, String> {
    let list = read(&folder().join("registry/index.json"));
    let list: Value = serde_json::from_str(&list).expect("the registry's list");
    let mut components = BTreeMap::new();
    for item in list.as_array().expect("a list") {
        if item["type"] != "registry:ui" {
            continue;
        }
        let name = item["name"].as_str().expect("a name");
        let file = folder().join("registry").join(format!("{name}.json"));
        let file: Value = serde_json::from_str(&read(&file)).expect("a component's file");
        let source: String = file["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file["content"].as_str())
            .collect();
        // The list has `form`, and this style no file for it.
        if !source.is_empty() {
            components.insert(name.to_owned(), source);
        }
    }
    components
}

/// The names in `export { … }`.
fn exports(source: &str) -> BTreeSet<String> {
    source
        .split("export {")
        .skip(1)
        .filter_map(|rest| rest.split('}').next())
        .flat_map(|names| names.split(','))
        .map(|name| name.trim().trim_start_matches("type ").to_owned())
        .filter(|name| !name.is_empty())
        .collect()
}

/// The values of every `variant` and `size`: the keys of `cva`'s `variants`, and the words of
/// `variant?: "default" | "destructive"`.
fn variants(source: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut inside = false;
    for line in source.lines() {
        let indent = line.len() - line.trim_start().len();
        let word = line.trim();
        match word {
            "variants: {" => inside = true,
            "}," | "}" if indent <= 4 => inside = false,
            _ => {}
        }
        if inside
            && indent == 8
            && let Some((name, _)) = word.split_once(':')
        {
            found.insert(name.trim_matches('"').to_owned());
        }
        if let Some(values) = word
            .strip_prefix("variant?:")
            .or_else(|| word.strip_prefix("size?:"))
        {
            found.extend(
                values
                    .split('|')
                    .map(|value| value.trim().trim_matches('"').to_owned()),
            );
        }
    }
    found
}

/// `inline-start` is `InlineStart` in Rust.
fn pascal(name: &str) -> String {
    name.split('-')
        .map(|word| {
            let mut letters = word.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}

/// The kit's own sources by file name.
fn sources() -> BTreeMap<String, String> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    std::fs::read_dir(&folder)
        .expect("src")
        .map(|entry| {
            let path = entry.expect("a file").path();
            let name = path.file_stem().expect("a name").to_string_lossy();
            (name.into_owned(), read(&path))
        })
        .collect()
}

/// The names in the kit's `shadcn:` paragraphs, each in backticks.
fn counterparts(sources: &BTreeMap<String, String>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for source in sources.values() {
        let mut inside = false;
        for line in source.lines() {
            let Some(doc) = line.trim().strip_prefix("///") else {
                inside = false;
                continue;
            };
            let doc = doc.trim();
            if doc.is_empty() {
                inside = false;
            }
            inside |= doc.starts_with("shadcn:");
            if inside {
                found.extend(doc.split('`').skip(1).step_by(2).map(str::to_owned));
            }
        }
    }
    found
}

/// The lines of a list that say something: `#` starts a comment.
fn lines(file: &str) -> Vec<String> {
    read(&folder().join(file))
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// A line of `exceptions.txt`: `component | what differs | why`.
struct Exception {
    component: String,
    /// What the component's file calls it: a name it exports or a class.
    what: String,
    why: String,
}

fn exceptions() -> Vec<Exception> {
    lines("exceptions.txt")
        .iter()
        .map(|line| {
            let parts: Vec<_> = line.split(" | ").map(str::trim).collect();
            let [component, what, why] = parts[..] else {
                panic!("exceptions.txt: `component | what differs | why`, not {line:?}");
            };
            Exception {
                component: component.into(),
                what: what.trim_matches('`').into(),
                why: why.into(),
            }
        })
        .collect()
}

#[test]
fn nothing_is_left_out() {
    let registry = registry();
    assert_eq!(registry.len(), 64, "shadcn has other components");
    let sources = sources();
    let kit = counterparts(&sources);
    let to_come: BTreeSet<_> = lines("to_come.txt").into_iter().collect();
    let excused: BTreeSet<_> = exceptions()
        .into_iter()
        .map(|exception| (exception.component, exception.what))
        .collect();
    for component in &to_come {
        assert!(
            registry.contains_key(component),
            "to_come.txt: shadcn has no {component}"
        );
    }
    let mut missing = Vec::new();
    for (component, source) in &registry {
        let file = component.replace('-', "_");
        if to_come.contains(component) {
            assert!(
                !sources.contains_key(&file),
                "{component} is in the kit: take it out of to_come.txt"
            );
            continue;
        }
        let Some(own) = sources.get(&file) else {
            missing.push(format!("{component}: src/{file}.rs"));
            continue;
        };
        for name in exports(source) {
            if !kit.contains(&name) && !excused.contains(&(component.clone(), name.clone())) {
                missing.push(format!("{component}: {name}"));
            }
        }
        // What a component's file takes from `menu.rs` is its own too.
        let own = format!("{own}{}", sources["menu"]);
        for variant in variants(source) {
            let named = format!("    {},", pascal(&variant));
            if !own.lines().any(|line| line == named) {
                missing.push(format!("{component}: the variant {variant}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "neither in the kit (a `shadcn:` line in its doc), nor in to_come.txt or \
         exceptions.txt:\n{}",
        missing.join("\n")
    );
}

#[test]
fn the_exceptions_are_real() {
    let registry = registry();
    let sources = sources();
    let kit = counterparts(&sources);
    let mut wrong = Vec::new();
    for Exception {
        component,
        what,
        why,
    } in exceptions()
    {
        if why.split_whitespace().count() < 4 {
            wrong.push(format!("{component}: {what}: say why"));
        }
        let Some(source) = registry.get(&component) else {
            wrong.push(format!("shadcn has no {component}"));
            continue;
        };
        if !source.contains(&what) {
            wrong.push(format!("{component}: shadcn's has no {what} any more"));
        }
        if exports(source).contains(&what) {
            if kit.contains(&what) {
                wrong.push(format!("{component}: the kit has {what} now"));
            }
            continue;
        }
        // The kit's files write down the classes they draw, beside the code that does.
        let file = component.replace('-', "_");
        for own in sources
            .get(&file)
            .into_iter()
            .chain(file.ends_with("_menu").then(|| &sources["menu"]))
        {
            let drawn = own
                .lines()
                .map(str::trim)
                .any(|line| line.starts_with("//") && line.contains(&what));
            if drawn {
                wrong.push(format!("{component}: the kit draws {what} now"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
