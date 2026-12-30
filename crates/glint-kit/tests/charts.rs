//! What a chart draws is what Recharts draws: every line, shape and word of `shadcn/nova.json`'s
//! `charts`, in the order they lie over each other.

use glint_kit::chart::{PaintedMark, painted_marks};
use gpui_kit::{Hsla, TestAppContext, px};
use serde_json::Value;

use crate::shadcn::{
    LOOKS, channels, nova, numbers, object, same_color, set_look, show_case, stage,
};

/// Half a pixel, as for a box.
const NEAR: f64 = 0.5 + 1e-3;
/// The browser adds up a small circle of a few straight pieces, and says it is shorter than it is.
const LONG: f64 = 0.026;

#[gpui_kit::test]
fn every_chart_is_the_original(cx: &mut TestAppContext) {
    let nova = nova();
    let (window, shown) = stage(cx);
    let mut wrong = Vec::new();
    for look in LOOKS {
        window.update(|_, cx| set_look(look, cx));
        for (case, measured) in object(&nova["charts"]) {
            show_case(window, &shown, case, px(0.));
            let mut drawn = painted_marks();
            if case == "chart/line-dots-custom" {
                // The inside of an icon is a circle under it: GPUI draws an SVG in one color.
                let icon = |mark: &PaintedMark| matches!(mark, PaintedMark::Icon { .. });
                let under: Vec<_> = drawn.windows(2).map(|two| icon(&two[1])).collect();
                let mut under = under.into_iter().chain([false]);
                drawn.retain(|_| !under.next().expect("one for each"));
            }
            let measured = measured.as_array().expect("a list of marks");
            if drawn.len() != measured.len() {
                wrong.push(format!(
                    "{case} ({look}): {} marks, and shadcn's {}",
                    drawn.len(),
                    measured.len()
                ));
            }
            for (ix, (drawn, measured)) in drawn.iter().zip(measured).enumerate() {
                for what in compare(&nova, drawn, measured, look) {
                    wrong.push(format!("{case} ({look}): mark {ix} {what}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Everything about a mark that is not as measured.
fn compare(nova: &Value, drawn: &PaintedMark, measured: &Value, look: &str) -> Vec<String> {
    let mut colors = measured[look].clone();
    let mut wrong = Vec::new();
    match drawn {
        PaintedMark::Path {
            lines,
            fill,
            stroke,
        } if measured["points"].is_array() => {
            let points = measured["points"].as_array().expect("points");
            for point in points {
                let far = away(lines, &numbers(point));
                if far > NEAR {
                    let from = lines.first().and_then(|line| line.first());
                    let to = lines.last().and_then(|line| line.last());
                    wrong.push(format!(
                        "is {far:.2} px from {point}: it goes from {from:.2?} to {to:.2?}"
                    ));
                    break;
                }
            }
            let long: f64 = lines.iter().map(|line| length(line)).sum();
            let wanted = number(&measured["length"]);
            if (long - wanted).abs() > NEAR + wanted * LONG {
                wrong.push(format!("is {long:.2} px long, and shadcn's {wanted}"));
            }
            compare_colors(&mut wrong, "fill", fill, &colors["fill"]);
            let line = stroke.as_ref().map(|stroke| stroke.0);
            let of_line = match &colors["stroke"] {
                Value::Null => Value::Array(Vec::new()),
                color => Value::Array(vec![color.clone()]),
            };
            compare_colors(&mut wrong, "line", line.as_slice(), &of_line);
            if let Some((_, width, dash)) = stroke {
                let wanted = measured["width"].as_f64().unwrap_or(0.);
                if (f64::from(*width) - wanted).abs() > 1e-3 {
                    wrong.push(format!("has a line of {width} px, and shadcn's {wanted}"));
                }
                // `pathLength` of a line that is all there is one dash.
                let dash = dash.map_or(0., f64::from);
                let wanted = measured["dash"].as_f64().unwrap_or(0.);
                if (dash - wanted).abs() > 1e-3 {
                    wrong.push(format!("has dashes of {dash} px, and shadcn's {wanted}"));
                }
            }
        }
        PaintedMark::Words {
            said,
            at,
            anchor,
            size,
            turn,
        } if measured["said"].is_array() => {
            let words: Vec<_> = said
                .iter()
                .map(|(text, weight, _)| serde_json::json!([text, f64::from(*weight)]))
                .collect();
            let wanted: Vec<_> = measured["said"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|said| serde_json::json!([said[0], number(&said[1])]))
                .collect();
            if words != wanted {
                wrong.push(format!("says {words:?}, and shadcn's {wanted:?}"));
            }
            let wanted = numbers(&measured["at"]);
            if (at[0] - wanted[0]).abs() > NEAR || (at[1] - wanted[1]).abs() > NEAR {
                wrong.push(format!(
                    "says {:?} at {at:.2?}, and shadcn's {} at {wanted:?}",
                    said[0].0, measured["said"][0][0]
                ));
            }
            if *anchor != measured["anchor"] {
                wrong.push(format!(
                    "is held at the {anchor}, and shadcn's {}",
                    measured["anchor"]
                ));
            }
            if (f64::from(*size) - number(&measured["size"])).abs() > 1e-3 {
                wrong.push(format!("is in {size}, and shadcn's {}", measured["size"]));
            }
            let off = (turn - number(&measured["turn"])).rem_euclid(360.);
            if off.min(360. - off) > 1. {
                wrong.push(format!(
                    "is turned {turn:.1}, and shadcn's {}",
                    measured["turn"]
                ));
            }
            if measured["dark"]["said"][0] == measured["light"]["said"][0]
                && numbers(&colors["said"][0])[..3] == [0.4; 3]
            {
                // shadcn's own class does not reach a tick (`exceptions.txt`).
                let muted = &nova["tokens"][look]["muted-foreground"];
                colors["said"][0] = muted.clone();
            }
            let ink: Vec<_> = said.iter().map(|(_, _, color)| *color).collect();
            compare_colors(&mut wrong, "words", &ink, &colors["said"]);
        }
        PaintedMark::Icon { at, side, color } if measured["icon"] == true => {
            let wanted = numbers(&measured["at"]);
            if (at[0] - wanted[0]).abs() > NEAR
                || (at[1] - wanted[1]).abs() > NEAR
                || (side - number(&measured["side"])).abs() > NEAR
            {
                wrong.push(format!("is an icon at {at:?}, and shadcn's at {wanted:?}"));
            }
            let wanted = Value::Array(vec![colors["stroke"].clone()]);
            compare_colors(&mut wrong, "icon", &[*color], &wanted);
        }
        _ => {
            let kind = match drawn {
                PaintedMark::Path { lines, .. } => format!("a path {:.1?}", lines.first()),
                PaintedMark::Words { said, .. } => format!("the words {:?}", said[0].0),
                PaintedMark::Icon { .. } => "an icon".into(),
            };
            let kind: String = kind.chars().take(120).collect();
            let what = ["points", "said", "icon"]
                .into_iter()
                .find(|what| !measured[what].is_null());
            wrong.push(format!(
                "is {kind}, and shadcn's has {what:?} {}",
                measured["said"]
            ));
        }
    }
    wrong
}

fn compare_colors(wrong: &mut Vec<String>, of: &str, drawn: &[Hsla], measured: &Value) {
    // What is not seen is not measured.
    let drawn: Vec<_> = drawn.iter().filter(|color| color.a > 0.).collect();
    let wanted = measured.as_array().expect("colors");
    let same = drawn.len() == wanted.len()
        && drawn
            .iter()
            .zip(wanted)
            .all(|(drawn, wanted)| same_color(wanted, **drawn));
    if !same {
        let drawn: Vec<_> = drawn.iter().map(|color| channels(**color)).collect();
        wrong.push(format!("has the {of} {drawn:.3?}, and shadcn's {measured}"));
    }
}

fn number(value: &Value) -> f64 {
    value.as_f64().expect("a number")
}

fn length(line: &[[f64; 2]]) -> f64 {
    line.windows(2)
        .map(|ends| (ends[1][0] - ends[0][0]).hypot(ends[1][1] - ends[0][1]))
        .sum()
}

/// How far a point is from what is drawn.
fn away(lines: &[Vec<[f64; 2]>], point: &[f64]) -> f64 {
    let mut least = f64::INFINITY;
    for ends in lines.iter().flat_map(|line| line.windows(2)) {
        let [dx, dy] = [ends[1][0] - ends[0][0], ends[1][1] - ends[0][1]];
        let [px, py] = [point[0] - ends[0][0], point[1] - ends[0][1]];
        let long = dx * dx + dy * dy;
        let along = if long == 0. {
            0.
        } else {
            ((px * dx + py * dy) / long).clamp(0., 1.)
        };
        least = least.min((px - dx * along).hypot(py - dy * along));
    }
    least
}
