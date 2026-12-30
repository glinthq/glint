//! Calendars, carousels and charts in a person's hands.

use std::cell::Cell;
use std::rc::Rc;

use glint_kit::calendar::{
    Calendar, CalendarCaption, CalendarLocale, CalendarMatcher, CalendarMode, CalendarRange,
    CalendarSelection,
};
use glint_kit::carousel::{
    Carousel, CarouselApi, CarouselContent, CarouselEvent, CarouselItem, CarouselNext,
    CarouselOptions, CarouselOrientation, CarouselPrevious, CarouselStep,
};
use glint_kit::chart::{
    Area, Bar, CartesianChart, CartesianLayout, ChartAxis, ChartColor, ChartConfig, ChartContainer,
    ChartEntry, ChartIndicator, ChartLegend, ChartLegendContent, ChartRow, ChartTooltip,
    ChartTooltipContent, ChartValue, LabelList, Line, PaintedMark, Pie, PieChart, PolarAngleAxis,
    PolarGrid, PolarRadiusAxis, Radar, RadarChart, RadialBar, RadialBarChart, painted_marks,
};
use gpui_kit::{
    InteractiveElement as _, IntoElement as _, Modifiers, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, VisualTestContext, div, point,
    px,
};
use jiff::civil::{Date, Weekday, date};

use crate::cases::january;
use crate::small_parts::{Said, click, is_there, keys, still, tab};

fn calendar() -> Calendar {
    Calendar::new("calendar")
        .default_month(january(1))
        .today(january(14))
}

/// A calendar that says what is picked in it.
fn heard(
    cx: &mut TestAppContext,
    change: impl Fn(Calendar) -> Calendar + 'static,
) -> (&mut VisualTestContext, Said<CalendarSelection>) {
    let said = Said::new();
    let hears = said.clone();
    let window = still(cx, move || {
        let hears = hears.hears();
        change(calendar())
            .on_select(move |picked, window, cx| hears(picked, window, cx))
            .into_any_element()
    });
    (window, said)
}

fn day(window: &mut VisualTestContext, day: i8) {
    click(window, format!("calendar-day {}", january(day)).leak());
}

#[gpui_kit::test]
fn arrows_walk_a_calendar(cx: &mut TestAppContext) {
    let (window, said) = heard(cx, |it| it.auto_focus(true));
    // It comes with the keyboard at today.
    let mut goes = |by: &'static str, to: Date| {
        keys(window, by);
        keys(window, "enter");
        let picked = said.take().pop().expect(by);
        assert_eq!(picked.day(), Some(to), "after {by}");
    };
    goes("right", january(15));
    goes("left left", january(13));
    goes("down", january(20));
    goes("up up", january(6));
    goes("end", january(10));
    goes("home", january(4));
    goes("pagedown", date(2026, 2, 4));
    goes("pageup", january(4));
    goes("shift-pagedown", date(2027, 1, 4));
    goes("shift-pageup", january(4));
    // Over the edge of a month it turns the page.
    goes("up", date(2025, 12, 28));
    assert!(is_there(window, "calendar-month 2025-12"));
}

#[gpui_kit::test]
fn tab_comes_to_one_day_of_a_calendar(cx: &mut TestAppContext) {
    let (window, said) = heard(cx, |it| it);
    // Its two arrows, and today.
    tab(window);
    tab(window);
    tab(window);
    keys(window, "space");
    let days: Vec<_> = said.take().iter().map(CalendarSelection::day).collect();
    assert_eq!(days, [Some(january(14))]);
}

#[gpui_kit::test]
fn a_day_is_picked_and_let_go(cx: &mut TestAppContext) {
    let (window, said) = heard(cx, |it| it);
    day(window, 20);
    day(window, 21);
    day(window, 21);
    let days: Vec<_> = said.take().iter().map(CalendarSelection::day).collect();
    assert_eq!(days, [Some(january(20)), Some(january(21)), None]);
}

#[gpui_kit::test]
fn a_required_day_stays(cx: &mut TestAppContext) {
    let (window, said) = heard(cx, |it| it.required(true));
    day(window, 20);
    said.take();
    day(window, 20);
    assert!(said.take().iter().all(|it| it.day() == Some(january(20))));
}

#[gpui_kit::test]
fn several_days_are_picked_up_to_the_most(cx: &mut TestAppContext) {
    let (window, said) = heard(cx, |it| it.mode(CalendarMode::Multiple).max(2));
    day(window, 5);
    day(window, 7);
    assert_eq!(
        said.take().last().map(|it| it.days().to_vec()),
        Some(vec![january(5), january(7)])
    );
    day(window, 5);
    assert_eq!(
        said.take().last().map(|it| it.days().to_vec()),
        Some(vec![january(7)])
    );
}

#[gpui_kit::test]
fn a_range_is_picked_by_its_two_ends(cx: &mut TestAppContext) {
    let (window, said) = heard(cx, |it| it.mode(CalendarMode::Range));
    day(window, 20);
    day(window, 9);
    let range = said.take().last().and_then(CalendarSelection::range);
    assert_eq!(range, Some(CalendarRange::new(january(9), january(20))));
    // One of its days cuts it, and one past it draws it out.
    day(window, 25);
    let range = said.take().last().and_then(CalendarSelection::range);
    assert_eq!(range, Some(CalendarRange::new(january(9), january(25))));
}

#[gpui_kit::test]
fn a_range_goes_over_no_day_that_is_off(cx: &mut TestAppContext) {
    let (window, said) = heard(cx, |it| {
        it.mode(CalendarMode::Range)
            .disabled(CalendarMatcher::Day(january(12)))
            .exclude_disabled(true)
    });
    day(window, 9);
    day(window, 12);
    assert_eq!(said.take().len(), 1, "a day that is off is not picked");
    day(window, 20);
    let range = said.take().last().and_then(CalendarSelection::range);
    assert_eq!(range.map(|it| it.from), Some(january(20)));
}

#[gpui_kit::test]
fn a_calendar_goes_no_further_than_its_months(cx: &mut TestAppContext) {
    let (window, _) = heard(cx, |it| it.end_month(date(2026, 2, 1)));
    click(window, "calendar-next");
    assert!(is_there(window, "calendar-month 2026-02"));
    click(window, "calendar-next");
    assert!(is_there(window, "calendar-month 2026-02"));
    click(window, "calendar-previous");
    click(window, "calendar-previous");
    assert!(is_there(window, "calendar-month 2025-12"));
}

#[gpui_kit::test]
fn a_month_is_chosen_from_a_list(cx: &mut TestAppContext) {
    let (window, _) = heard(cx, |it| it.caption_layout(CalendarCaption::Dropdown));
    click(window, "calendar-months");
    keys(window, "down enter");
    assert!(is_there(window, "calendar-month 2026-02"));
}

#[gpui_kit::test]
fn the_keyboard_stays_at_a_list_of_months(cx: &mut TestAppContext) {
    let (window, _) = heard(cx, |it| it.caption_layout(CalendarCaption::Dropdown));
    // Its two arrows come first.
    tab(window);
    tab(window);
    tab(window);
    keys(window, "down down enter");
    assert!(is_there(window, "calendar-month 2026-02"));
    keys(window, "down down enter");
    assert!(is_there(window, "calendar-month 2026-03"));
}

#[gpui_kit::test]
fn a_calendar_goes_back_into_its_limits(cx: &mut TestAppContext) {
    let end = Rc::new(Cell::new(date(2026, 12, 31)));
    let now = end.clone();
    let (window, _) = heard(cx, move |it| it.end_month(now.get()));
    for _ in 0..5 {
        click(window, "calendar-next");
    }
    assert!(is_there(window, "calendar-month 2026-06"));
    end.set(date(2026, 3, 1));
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    assert!(is_there(window, "calendar-month 2026-03"));
}

#[gpui_kit::test]
fn a_week_begins_where_the_owner_says(cx: &mut TestAppContext) {
    let (window, _) = heard(cx, |it| {
        it.locale(CalendarLocale {
            week_starts_on: Weekday::Monday,
            ..CalendarLocale::default()
        })
    });
    let first = window.debug_bounds("calendar-weekday 1").expect("Monday");
    let last = window.debug_bounds("calendar-weekday 0").expect("Sunday");
    assert!(first.left() < last.left());
    let monday = window
        .debug_bounds("calendar-day 2026-01-05")
        .expect("a day");
    assert!((monday.center().x - first.center().x).abs() < px(1.));
}

const SLIDES: [&str; 5] = ["one", "two", "three", "four", "five"];

fn slides(options: CarouselOptions, api: Option<&CarouselApi>, basis: f32) -> Carousel {
    let items = SLIDES.map(|name| {
        CarouselItem::new().basis(basis).child(
            div()
                .debug_selector(move || name.into())
                .h(px(60.))
                .w_full(),
        )
    });
    let carousel = Carousel::new("carousel")
        .options(options)
        .w(px(200.))
        .mx(px(50.))
        .child(CarouselContent::new().children(items))
        .child(CarouselPrevious::new().debug_selector(|| "previous".into()))
        .child(CarouselNext::new().debug_selector(|| "next".into()));
    match api {
        Some(api) => carousel.api(api),
        None => carousel,
    }
}

/// How far the slide stands from where the first one does.
fn at(window: &mut VisualTestContext, name: &'static str) -> f32 {
    let slide = window.debug_bounds(name).expect(name);
    (slide.left() - px(70.)).as_f32()
}

/// Presses the middle of the slides, goes `by` over `steps` of 16 ms, and lets go.
fn swipe(window: &mut VisualTestContext, by: f32, steps: u8) {
    let from = point(px(170.), px(50.));
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let to = |part: f32| from + point(px(by * part), px(0.));
    for step in 1..=steps {
        let part = f32::from(step) / f32::from(steps);
        window
            .executor()
            .advance_clock(std::time::Duration::from_millis(16));
        window.simulate_mouse_move(to(part), MouseButton::Left, Modifiers::none());
        window.run_until_parked();
    }
    window.simulate_mouse_up(to(1.), MouseButton::Left, Modifiers::none());
    window.run_until_parked();
}

fn shows(cx: &mut TestAppContext, options: CarouselOptions, basis: f32) -> &mut VisualTestContext {
    still(cx, move || slides(options, None, basis).into_any_element())
}

#[gpui_kit::test]
fn a_carousel_moves_by_its_buttons(cx: &mut TestAppContext) {
    let window = shows(cx, CarouselOptions::default(), 1.);
    assert_eq!(at(window, "one"), 0.);
    click(window, "previous");
    assert_eq!(at(window, "one"), 0., "there is none before the first");
    click(window, "next");
    assert_eq!(at(window, "two"), 0.);
    for _ in 0..5 {
        click(window, "next");
    }
    assert_eq!(at(window, "five"), 0., "it stands at the last");
    click(window, "previous");
    assert_eq!(at(window, "four"), 0.);
}

#[gpui_kit::test]
fn a_carousel_starts_where_its_owner_says(cx: &mut TestAppContext) {
    let options = CarouselOptions {
        start_index: 2,
        ..CarouselOptions::default()
    };
    let window = shows(cx, options, 1.);
    assert_eq!(at(window, "three"), 0.);
    // It is only where it starts.
    click(window, "next");
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    assert_eq!(at(window, "four"), 0.);
}

#[gpui_kit::test]
fn a_carousel_moves_by_arrows(cx: &mut TestAppContext) {
    let window = shows(cx, CarouselOptions::default(), 1.);
    // The first button is off, so Tab comes to the next one.
    tab(window);
    keys(window, "right right");
    assert_eq!(at(window, "three"), 0.);
    keys(window, "left");
    assert_eq!(at(window, "two"), 0.);
}

#[gpui_kit::test]
fn a_carousel_moves_by_a_drag(cx: &mut TestAppContext) {
    let window = shows(cx, CarouselOptions::default(), 1.);
    swipe(window, -120., 6);
    assert_eq!(at(window, "two"), 0., "a throw goes to the next");
    swipe(window, 130., 6);
    assert_eq!(at(window, "one"), 0.);
    swipe(window, -12., 6);
    assert_eq!(at(window, "one"), 0., "a small one goes back");
}

#[gpui_kit::test]
fn what_is_dragged_is_not_pressed(cx: &mut TestAppContext) {
    let said = Said::new();
    let hears = said.clone();
    let window = still(cx, move || {
        let hears = hears.hears();
        let button = div()
            .id("inside")
            .h(px(60.))
            .on_click(move |_, window, cx| hears(&(), window, cx));
        Carousel::new("carousel")
            .w(px(200.))
            .child(
                CarouselContent::new()
                    .child(CarouselItem::new().child(button))
                    .child(CarouselItem::new()),
            )
            .into_any_element()
    });
    swipe(window, -20., 30);
    assert_eq!(said.take().len(), 0);
    let middle = point(px(120.), px(50.));
    window.simulate_click(middle, Modifiers::none());
    assert_eq!(said.take().len(), 1, "a press after a drag is one again");
}

#[gpui_kit::test]
fn a_carousel_goes_round(cx: &mut TestAppContext) {
    let options = CarouselOptions {
        looped: true,
        ..CarouselOptions::default()
    };
    let window = shows(cx, options, 1.);
    click(window, "previous");
    assert_eq!(at(window, "five"), 0.);
    click(window, "next");
    assert_eq!(at(window, "one"), 0.);
    // On its way over the edge the last one stands before the first.
    window.simulate_mouse_down(
        point(px(170.), px(50.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    window.simulate_mouse_move(
        point(px(220.), px(50.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    for _ in 0..40 {
        window
            .executor()
            .advance_clock(std::time::Duration::from_millis(16));
        window.update(|window, _| window.refresh());
        window.run_until_parked();
    }
    assert!(at(window, "one") > 40.);
    let (last, first) = (at(window, "five"), at(window, "one"));
    assert!((first - last - 214.).abs() < 0.5, "{last} {first}");
}

#[gpui_kit::test]
fn a_carousel_shows_no_empty_place_at_its_end(cx: &mut TestAppContext) {
    let window = shows(cx, CarouselOptions::default(), 0.5);
    for _ in 0..6 {
        click(window, "next");
    }
    let end = window.debug_bounds("five").expect("the last").right();
    assert!((end - px(270.)).abs() < px(0.5), "{end}");
}

#[gpui_kit::test]
fn an_owner_moves_a_carousel_and_hears_of_it(cx: &mut TestAppContext) {
    let api = cx.update(CarouselApi::new);
    let said = Said::new();
    let _heard = cx.update(|cx| {
        let said = said.clone();
        api.on(cx, move |api, event, cx| {
            said.add((event, api.selected_scroll_snap(cx)));
        })
    });
    let drawn = api.clone();
    let options = CarouselOptions {
        slides_to_scroll: CarouselStep::Auto,
        ..CarouselOptions::default()
    };
    let window = still(cx, move || {
        slides(options, Some(&drawn), 0.5).into_any_element()
    });
    assert_eq!(said.take(), [(CarouselEvent::ReInit, 0)]);
    window.update(|_, cx| {
        assert_eq!(api.scroll_snap_list(cx).len(), 3, "two at a time");
        assert_eq!(api.slides_in_view(cx), [0, 1]);
        assert!(!api.can_scroll_prev(cx) && api.can_scroll_next(cx));
        api.scroll_to(2, cx);
    });
    window.run_until_parked();
    assert_eq!(
        said.take(),
        [(CarouselEvent::Select, 2), (CarouselEvent::Settle, 2)]
    );
    window.update(|_, cx| {
        assert_eq!(api.previous_scroll_snap(cx), 0);
        assert!((api.scroll_progress(cx) - 1.).abs() < 0.001);
        assert!(!api.can_scroll_next(cx));
    });
}

#[gpui_kit::test]
fn a_carousel_that_goes_down_does(cx: &mut TestAppContext) {
    let window = still(cx, || {
        let items = SLIDES.map(|name| {
            CarouselItem::new().child(div().debug_selector(move || name.into()).size_full())
        });
        Carousel::new("carousel")
            .orientation(CarouselOrientation::Vertical)
            .my(px(50.))
            .child(CarouselContent::new().h(px(100.)).children(items))
            .child(CarouselNext::new().debug_selector(|| "next".into()))
            .into_any_element()
    });
    let top = |window: &mut VisualTestContext, name| window.debug_bounds(name).unwrap().top();
    let first = top(window, "one");
    click(window, "next");
    assert_eq!(top(window, "two"), first);
}

/// What a tooltip said: what the row is called, and each number with its name.
type Reading = (String, Vec<(String, String)>);

fn visits() -> ChartConfig {
    ChartConfig::new()
        .with(
            "desktop",
            ChartEntry::new("Desktop").color(ChartColor::Chart(1)),
        )
        .with(
            "mobile",
            ChartEntry::new("Mobile").color(ChartColor::Chart(2)),
        )
}

fn rows() -> Vec<ChartRow> {
    [
        ("January", 1186., 80.),
        ("February", 305., 200.),
        ("March", 237., 120.),
    ]
    .map(|(month, desktop, mobile)| {
        ChartRow::new()
            .with("month", month)
            .with("desktop", desktop)
            .with("mobile", mobile)
    })
    .to_vec()
}

/// A tooltip whose words are kept as it is drawn.
fn told(said: &Said<Reading>) -> ChartTooltip {
    let said = said.clone();
    ChartTooltip::new().content_with(move |reading, _, _| {
        let label = reading.label.as_ref().map(ChartValue::plain);
        let numbers = reading.items.iter().map(|item| {
            let name = item.name.as_ref().unwrap_or(&item.key);
            let value = item.value.as_ref().map(ChartValue::grouped);
            (name.to_string(), value.unwrap_or_default().to_string())
        });
        said.add((label.unwrap_or_default().to_string(), numbers.collect()));
        ChartTooltipContent::new().reading(reading.clone())
    })
}

fn in_container(chart: impl gpui_kit::IntoElement) -> gpui_kit::AnyElement {
    ChartContainer::new("visits", visits())
        .debug_selector(|| "chart".into())
        .w(px(300.))
        .h(px(200.))
        .child(chart)
        .into_any_element()
}

fn point_at(window: &mut VisualTestContext, x: f32, y: f32) {
    let chart = window.debug_bounds("chart").expect("the chart is drawn");
    let at = chart.origin + point(px(x), px(y));
    window.simulate_mouse_move(at, None, Modifiers::none());
    window.run_until_parked();
}

fn says(label: &str, numbers: &[(&str, &str)]) -> Reading {
    let numbers = numbers
        .iter()
        .map(|(name, value)| ((*name).into(), (*value).into()));
    (label.into(), numbers.collect())
}

#[gpui_kit::test]
fn a_chart_says_its_numbers_under_the_pointer(cx: &mut TestAppContext) {
    let said = Said::new();
    let shown = Rc::new(Cell::new(0));
    let window = still(cx, {
        let (said, shown) = (said.clone(), shown.clone());
        move || {
            let tooltip = told(&said);
            let months = || ChartAxis::of("month");
            match shown.get() {
                0 => in_container(
                    CartesianChart::new(rows())
                        .x_axis(months())
                        .bar(Bar::new("desktop"))
                        .bar(Bar::new("mobile"))
                        .tooltip(tooltip),
                ),
                1 => in_container(
                    CartesianChart::new(rows())
                        .layout(CartesianLayout::Vertical)
                        .y_axis(months())
                        .area(Area::new("desktop"))
                        .line(Line::new("mobile"))
                        .tooltip(tooltip),
                ),
                2 => in_container(
                    RadarChart::new(rows())
                        .angle_axis(PolarAngleAxis::of("month"))
                        .radar(Radar::new("mobile"))
                        .tooltip(tooltip),
                ),
                3 => in_container(
                    RadialBarChart::new(rows())
                        .name_key("month")
                        .bar(RadialBar::new("mobile"))
                        .tooltip(tooltip),
                ),
                _ => in_container(
                    PieChart::new()
                        .pie(Pie::new(rows(), "mobile").name_key("month"))
                        .tooltip(tooltip),
                ),
            }
        }
    });
    let mut at = |chart: usize, [x, y]: [f32; 2]| {
        shown.set(chart);
        point_at(window, 299., 199.);
        window.update(|window, _| window.refresh());
        window.run_until_parked();
        said.take();
        point_at(window, x, y);
        assert!(
            is_there(window, "chart-tooltip"),
            "chart {chart} at {x}, {y}"
        );
        said.take().pop().expect("a reading")
    };
    let february = says("February", &[("desktop", "305"), ("mobile", "200")]);
    // Anywhere in the band of a row, and not only on its bars.
    assert_eq!(at(0, [150., 10.]), february);
    assert_eq!(at(0, [150., 160.]), february);
    assert_eq!(
        at(0, [20., 60.]),
        says("January", &[("desktop", "1,186"), ("mobile", "80")])
    );
    assert_eq!(at(1, [100., 100.]), february);
    // The first is above, and the others follow with the clock.
    assert_eq!(at(2, [150., 60.]), says("January", &[("mobile", "80")]));
    assert_eq!(at(2, [180., 110.]), says("February", &[("mobile", "200")]));
    // A sector of a pie has no row under it, only its own name.
    assert_eq!(at(4, [200., 80.]), says("", &[("January", "80")]));
    // The outermost ring is the last row.
    let (_, ring) = at(3, [150., 25.]);
    assert_eq!(ring[0].1, "120");
}

#[gpui_kit::test]
fn a_tooltip_goes_with_the_pointer(cx: &mut TestAppContext) {
    let said = Said::new();
    let hears = said.clone();
    let window = still(cx, move || {
        in_container(
            CartesianChart::new(rows())
                .x_axis(ChartAxis::of("month"))
                .bar(Bar::new("desktop"))
                .tooltip(told(&hears).default_index(2)),
        )
    });
    // The one that is asked for is there until a hand comes, and not after it.
    assert_eq!(said.take().pop().expect("a reading").0, "March");
    point_at(window, 20., 60.);
    assert_eq!(said.take().pop().expect("a reading").0, "January");
    point_at(window, 20., 230.);
    assert!(!is_there(window, "chart-tooltip"));
}

#[gpui_kit::test]
fn charts_side_by_side_are_each_their_own(cx: &mut TestAppContext) {
    for contained in [false, true] {
        let (first, second) = (Said::new(), Said::new());
        let (hears, other) = (first.clone(), second.clone());
        let window = still(cx, move || {
            let chart = |said: &Said<Reading>| {
                CartesianChart::new(rows())
                    .x_axis(ChartAxis::of("month"))
                    .line(Line::new("desktop"))
                    .tooltip(told(said))
            };
            let both = div()
                .flex()
                .w(px(600.))
                .h(px(200.))
                .child(chart(&hears).id("first"))
                .child(chart(&other).id("second"));
            if contained {
                in_container(both)
            } else {
                both.into_any_element()
            }
        });
        first.take();
        second.take();
        tab(window);
        assert!(!first.take().is_empty() && second.take().is_empty());
        tab(window);
        first.take();
        keys(window, "right");
        assert!(first.take().is_empty() && !second.take().is_empty());
    }
}

/// Two that are written in two places need no name of their own.
#[gpui_kit::test]
fn charts_of_two_places_come_to_a_stand(cx: &mut TestAppContext) {
    let window = still(cx, || {
        let last = rows().split_off(1);
        div()
            .flex()
            .w(px(600.))
            .h(px(200.))
            .child(CartesianChart::new(rows()).bar(Bar::new("desktop")))
            .child(CartesianChart::new(last).bar(Bar::new("mobile")))
            .into_any_element()
    });
    let animate = |window: &mut VisualTestContext, moves| {
        window.update(|_, cx| {
            let mut theme = glint_theme::theme(cx).clone();
            theme.motion.animations = moves;
            glint_theme::set_theme(theme, cx);
        });
    };
    let painted = |window: &mut VisualTestContext| {
        window
            .executor()
            .advance_clock(std::time::Duration::from_millis(700));
        window.update(|window, _| window.refresh());
        window.run_until_parked();
        painted_marks()
    };
    animate(window, true);
    for _ in 0..8 {
        painted(window);
    }
    let there = painted(window);
    assert!(!there.is_empty());
    animate(window, false);
    assert_eq!(there, painted(window));
}

#[gpui_kit::test]
fn a_chart_is_read_with_the_keyboard(cx: &mut TestAppContext) {
    let said = Said::new();
    let around = Said::new();
    let (hears, outer) = (said.clone(), around.clone());
    let window = still(cx, move || {
        let outer = outer.clone();
        div()
            .on_key_down(move |event, _, _| outer.add(event.keystroke.key.clone()))
            .child(in_container(
                CartesianChart::new(rows())
                    .x_axis(ChartAxis::of("month"))
                    .line(Line::new("desktop"))
                    .tooltip(told(&hears)),
            ))
            .into_any_element()
    });
    let month = |said: &Said<Reading>| said.take().pop().map(|(month, _)| month);
    // A press shows nothing that the pointer does not, and leaves the keyboard where it is.
    click(window, "chart");
    point_at(window, 20., 230.);
    said.take();
    keys(window, "right");
    assert_eq!(month(&said), None);

    tab(window);
    assert_eq!(month(&said).as_deref(), Some("January"));
    keys(window, "right");
    assert_eq!(month(&said).as_deref(), Some("February"));
    keys(window, "right right");
    assert_eq!(
        month(&said).as_deref(),
        Some("March"),
        "it stops at the last"
    );
    keys(window, "left");
    assert_eq!(month(&said).as_deref(), Some("February"));
    around.take();
    keys(window, "escape");
    assert!(!is_there(window, "chart-tooltip"));
    assert!(
        around.take().is_empty(),
        "Esc closed the tooltip and nothing else"
    );
    keys(window, "escape");
    assert_eq!(around.take(), ["escape"], "and the next one is the owner's");
    keys(window, "enter");
    assert_eq!(month(&said).as_deref(), Some("February"));
    window.update(|window, cx| window.blur(cx));
    window.run_until_parked();
    assert!(!is_there(window, "chart-tooltip"));
}

#[gpui_kit::test]
fn a_legend_names_every_series(cx: &mut TestAppContext) {
    let window = still(cx, || {
        in_container(
            CartesianChart::new(rows())
                .bar(Bar::new("mobile"))
                .bar(Bar::new("desktop"))
                .legend(ChartLegend::new().content(ChartLegendContent::new())),
        )
    });
    let [first, second] = ["chart-legend-item 0", "chart-legend-item 1"]
        .map(|name| window.debug_bounds(name).expect(name));
    assert!(first.right() < second.left());
    assert!(!is_there(window, "chart-legend-item 2"));
    // It has its own room under the bars.
    let lowest = bars().iter().map(|bar| bar[1] + bar[3]).fold(0., f64::max);
    let chart = window.debug_bounds("chart").expect("the chart");
    assert!(lowest <= f64::from((first.top() - chart.top()).as_f32()));
}

/// The bars as they were painted last: left, top, width and height.
fn bars() -> Vec<[f64; 4]> {
    let mut found = Vec::new();
    for mark in painted_marks() {
        let PaintedMark::Path { lines, fill, .. } = mark else {
            continue;
        };
        if fill.is_empty() {
            continue;
        }
        let spots = || lines.iter().flatten();
        let ends = |of: usize| {
            let least = spots().map(|at| at[of]).fold(f64::INFINITY, f64::min);
            let most = spots().map(|at| at[of]).fold(f64::NEG_INFINITY, f64::max);
            [least, most - least]
        };
        let ([x, width], [y, height]) = (ends(0), ends(1));
        found.push([x, y, width, height]);
    }
    found
}

/// How high the first bar is as its number halves: before, on the way, and at the end.
fn heights(cx: &mut TestAppContext, moves: bool) -> [f64; 3] {
    let number = Rc::new(Cell::new(100.));
    let window = still(cx, {
        let number = number.clone();
        move || {
            let row = |n: f64| ChartRow::new().with("desktop", n);
            in_container(
                CartesianChart::new([row(number.get()), row(100.)]).bar(Bar::new("desktop")),
            )
        }
    });
    window.update(|_, cx| {
        let mut theme = glint_theme::theme(cx).clone();
        theme.motion.animations = moves;
        glint_theme::set_theme(theme, cx);
    });
    let mut after = |ms| {
        window
            .executor()
            .advance_clock(std::time::Duration::from_millis(ms));
        window.update(|window, _| window.refresh());
        window.run_until_parked();
        bars()[0][3]
    };
    let before = after(2000);
    number.set(50.);
    after(0);
    [before, after(400), after(1200)]
}

#[gpui_kit::test]
fn new_numbers_move_a_chart(cx: &mut TestAppContext) {
    let [before, between, end] = heights(cx, true);
    assert!((end - before / 2.).abs() < 0.1, "{before} to {end}");
    assert!(between < before && between > end, "{between} of {before}");
}

#[gpui_kit::test]
fn a_still_interface_has_still_charts(cx: &mut TestAppContext) {
    let [before, between, end] = heights(cx, false);
    assert!((between - before / 2.).abs() < 0.1, "{before} to {between}");
    assert!((between - end).abs() < 0.1);
}

#[gpui_kit::test]
fn a_chart_of_nothing_is_drawn(cx: &mut TestAppContext) {
    let numbers: [&[f64]; 6] = [
        &[],
        &[5.],
        &[0., 0.],
        &[f64::NAN, 1.],
        &[f64::INFINITY, -3.],
        &[1e300, -1e300],
    ];
    let shown = Rc::new(Cell::new((0, 0, px(300.))));
    let window = still(cx, {
        let shown = shown.clone();
        move || {
            let (which, kind, wide) = shown.get();
            let rows: Vec<_> = numbers[which]
                .iter()
                .map(|n| ChartRow::new().with("month", "May").with("desktop", *n))
                .collect();
            let tooltip = ChartTooltip::new().default_index(1);
            let chart = match kind {
                0 => CartesianChart::new(rows)
                    .x_axis(ChartAxis::of("month"))
                    .y_axis(ChartAxis::new())
                    .area(Area::new("desktop").stack("a"))
                    .bar(Bar::new("desktop").radius(4.).label(LabelList::new()))
                    .line(Line::new("desktop"))
                    .tooltip(tooltip)
                    .into_any_element(),
                1 => PieChart::new()
                    .pie(
                        Pie::new(rows, "desktop")
                            .inner_radius(20.)
                            .corner_radius(4.)
                            .padding_angle(5.),
                    )
                    .tooltip(tooltip)
                    .into_any_element(),
                2 => RadarChart::new(rows)
                    .grid(PolarGrid::new())
                    .radius_axis(PolarRadiusAxis::new())
                    .radar(Radar::new("desktop"))
                    .tooltip(tooltip)
                    .into_any_element(),
                _ => RadialBarChart::new(rows)
                    .grid(PolarGrid::new())
                    .bar(RadialBar::new("desktop").background().corner_radius(9.))
                    .tooltip(tooltip)
                    .into_any_element(),
            };
            ChartContainer::new(kind, visits())
                .debug_selector(|| "chart".into())
                .w(wide)
                .h(wide)
                .child(chart)
                .into_any_element()
        }
    });
    for (which, numbers) in numbers.iter().enumerate() {
        for kind in 0..4 {
            for wide in [300., 30., 0.] {
                shown.set((which, kind, px(wide)));
                window.update(|window, _| window.refresh());
                window.run_until_parked();
                point_at(window, wide / 2., wide / 2.);
                for mark in painted_marks() {
                    let PaintedMark::Path { lines, .. } = mark else {
                        continue;
                    };
                    let all = lines.iter().flatten().flatten().all(|n| n.is_finite());
                    assert!(all, "chart {kind} of {numbers:?} at {wide}");
                }
            }
        }
    }
}

#[gpui_kit::test]
fn dashes_stand_one_under_another(cx: &mut TestAppContext) {
    let window = still(cx, || {
        in_container(
            CartesianChart::new(rows())
                .bar(Bar::new("desktop"))
                .bar(Bar::new("mobile"))
                .tooltip(
                    ChartTooltip::new()
                        .default_index(1)
                        .content(ChartTooltipContent::new().indicator(ChartIndicator::Dashed)),
                ),
        )
    });
    let line = window
        .debug_bounds("chart-tooltip-indicator 0")
        .expect("the line");
    let dashes = window.update(|window, _| {
        let place = line.scale(window.scale_factor());
        let quads = window.painted_quads();
        let within = quads.iter().filter(|quad| {
            let of = quad.bounds;
            of.left() >= place.left() && of.right() <= place.right() && of.top() >= place.top()
        });
        within
            .filter(|quad| quad.bounds.bottom() <= place.bottom())
            .map(|quad| (quad.bounds.left(), quad.bounds.size.width))
            .collect::<Vec<_>>()
    });
    assert!(dashes.len() >= 2, "{dashes:?}");
    assert!(dashes.iter().all(|dash| *dash == dashes[0]), "{dashes:?}");
}
