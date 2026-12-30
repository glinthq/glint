//! `calendar`: a month of days, to pick one, a few, or all from one to another.
//!
//! ```ignore
//! Calendar::new("due").selected(self.due).on_select(cx.listener(|this, picked, _, cx| {
//!     this.due = picked.day();
//!     cx.notify();
//! }))
//! Calendar::new("away").mode(CalendarMode::Range).number_of_months(2)
//! ```
//!
//! Tab comes to one day of it. From there ← and → go a day, ↑ and ↓ a week, Page Up and Page Down
//! a month, Home and End to the ends of the week; with ⇧ the first two go a month, ↑ and ↓ a year,
//! and the pages a year. ↵ and Space pick.
//!
//! It is written here and not taken from gpui-base's `Calendar`, which knows one day and a range
//! but not several days, nor shadcn's captions, week numbers and limits. How it behaves is React
//! Day Picker's, which shadcn's stands on. The words are the owner's to give: [`CalendarLocale`].

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::LayoutDirection;
use gpui_kit::base::LogicalStyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, RenderOnce,
    Role, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Window, canvas,
    div, px, relative,
};
use jiff::ToSpan as _;
use jiff::civil::{Date, Weekday};
use smallvec::SmallVec;

use crate::button::{Button, ButtonSize, ButtonVariant};
use crate::context::{OnSurface, current};
use crate::part::{dressed, part};
use crate::select::{Select, SelectOption};
use crate::tokens::{self, Outline, TEXT_SM, TEXT_XS, colors, rem};

/// `--cell-size: --spacing(7)`
const CELL: Pixels = rem(1.75);
/// Where the day with the keyboard is, once that is known, and its corners.
type Ringed = Cell<Option<(Bounds<Pixels>, Outline)>>;

/// `focus-visible:ring-3` of a day.
const RING: Pixels = px(3.);
/// `after:w-4`: how far the ground of a range's end goes under it.
const UNDER: Pixels = rem(1.);
/// How many days in a row the keyboard passes over, looking for one that can be picked.
const PASSED: usize = 365;

/// How much can be picked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalendarMode {
    /// One day.
    #[default]
    Single,
    /// Several days.
    Multiple,
    /// All days from one to another.
    Range,
}

/// The days from one to another, both included. The second press gives it its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarRange {
    /// The first day.
    pub from: Date,
    /// The last day, once it is picked.
    pub to: Option<Date>,
}

impl CalendarRange {
    /// From `from` to `to`.
    pub fn new(from: Date, to: Date) -> Self {
        Self { from, to: Some(to) }
    }

    /// One that has its first day only.
    pub fn since(from: Date) -> Self {
        Self { from, to: None }
    }

    /// Whether `date` is one of its days.
    pub fn contains(&self, date: Date) -> bool {
        let to = self.to.unwrap_or(self.from);
        (self.from.min(to)..=self.from.max(to)).contains(&date)
    }

    /// The range after a press on `date`: `addToRange` of React Day Picker.
    fn with(range: Option<Self>, date: Date, limits: &Limits) -> Option<Self> {
        let [min, max] = [limits.min, limits.max].map(|limit| limit.unwrap_or(0));
        // One day is a range by itself, unless a range has to be longer.
        let alone = Self {
            from: date,
            to: (min == 0).then_some(date),
        };
        let next = match range {
            None => alone,
            Some(Self { from, to: None }) if from == date => {
                if min == 0 {
                    Self::new(from, date)
                } else if limits.required {
                    Self::since(from)
                } else {
                    return None;
                }
            }
            Some(Self { from, to: None }) => Self::new(from.min(date), from.max(date)),
            Some(Self { from, to: Some(to) }) => {
                if from == date && to == date {
                    if !limits.required {
                        return None;
                    }
                    Self::new(from, to)
                } else if from == date || to == date {
                    alone
                } else if date < from {
                    Self::new(date, to)
                } else {
                    Self::new(from, date)
                }
            }
        };
        let days = next.to.map(|to| days_between(next.from, to));
        let misses = days.is_some_and(|days| max > 0 && days > max || min > 1 && days < min);
        Some(if misses { Self::since(date) } else { next })
    }
}

/// How many days `to` is after `from`; 0 if it is before.
fn days_between(from: Date, to: Date) -> u32 {
    let days = from.until(to).map_or(0, |span| span.get_days());
    u32::try_from(days).unwrap_or(0)
}

/// What is picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalendarSelection {
    /// One day, or none.
    Single(Option<Date>),
    /// Several days, in the order in which they were picked.
    Multiple(Vec<Date>),
    /// A range, or none.
    Range(Option<CalendarRange>),
}

impl CalendarSelection {
    fn nothing(mode: CalendarMode) -> Self {
        match mode {
            CalendarMode::Single => Self::Single(None),
            CalendarMode::Multiple => Self::Multiple(Vec::new()),
            CalendarMode::Range => Self::Range(None),
        }
    }

    /// How much it can hold.
    pub fn mode(&self) -> CalendarMode {
        match self {
            Self::Single(_) => CalendarMode::Single,
            Self::Multiple(_) => CalendarMode::Multiple,
            Self::Range(_) => CalendarMode::Range,
        }
    }

    /// The day of a [`CalendarMode::Single`].
    pub fn day(&self) -> Option<Date> {
        match self {
            Self::Single(day) => *day,
            _ => None,
        }
    }

    /// The days of a [`CalendarMode::Multiple`].
    pub fn days(&self) -> &[Date] {
        match self {
            Self::Multiple(days) => days,
            _ => &[],
        }
    }

    /// The range of a [`CalendarMode::Range`].
    pub fn range(&self) -> Option<CalendarRange> {
        match self {
            Self::Range(range) => *range,
            _ => None,
        }
    }

    /// Whether `date` is picked.
    pub fn contains(&self, date: Date) -> bool {
        match self {
            Self::Single(day) => *day == Some(date),
            Self::Multiple(days) => days.contains(&date),
            Self::Range(range) => range.is_some_and(|range| range.contains(date)),
        }
    }

    /// What is picked after a press on `date`, or none if the press is not to do anything.
    fn pressed(&self, date: Date, limits: &Limits) -> Option<Self> {
        let count = |limit: Option<u32>| limit.and_then(|limit| usize::try_from(limit).ok());
        Some(match self {
            Self::Single(day) => {
                Self::Single((limits.required || *day != Some(date)).then_some(date))
            }
            Self::Multiple(days) if days.contains(&date) => {
                let least = count(limits.min) == Some(days.len());
                if least || limits.required && days.len() == 1 {
                    return None;
                }
                Self::Multiple(days.iter().copied().filter(|day| *day != date).collect())
            }
            // One more than there may be: it starts anew.
            Self::Multiple(days) if count(limits.max) == Some(days.len()) => {
                Self::Multiple(vec![date])
            }
            Self::Multiple(days) => Self::Multiple(days.iter().copied().chain([date]).collect()),
            Self::Range(range) => {
                let mut next = CalendarRange::with(*range, date, limits);
                if let Some(CalendarRange { from, to: Some(to) }) = next
                    && limits.exclude_disabled
                    && from
                        .series(1.day())
                        .take_while(|day| *day <= to)
                        .any(|day| limits.is_disabled(day))
                {
                    next = Some(CalendarRange::since(date));
                }
                Self::Range(next)
            }
        })
    }
}

impl From<Date> for CalendarSelection {
    fn from(day: Date) -> Self {
        Self::Single(Some(day))
    }
}

impl From<Option<Date>> for CalendarSelection {
    fn from(day: Option<Date>) -> Self {
        Self::Single(day)
    }
}

impl From<Vec<Date>> for CalendarSelection {
    fn from(days: Vec<Date>) -> Self {
        Self::Multiple(days)
    }
}

impl From<CalendarRange> for CalendarSelection {
    fn from(range: CalendarRange) -> Self {
        Self::Range(Some(range))
    }
}

impl From<Option<CalendarRange>> for CalendarSelection {
    fn from(range: Option<CalendarRange>) -> Self {
        Self::Range(range)
    }
}

/// Some of the days: those that cannot be picked, or are not shown.
#[derive(Clone)]
pub enum CalendarMatcher {
    /// This day.
    Day(Date),
    /// These days.
    Days(Vec<Date>),
    /// All days from the one to the other.
    Range(CalendarRange),
    /// All days before this one.
    Before(Date),
    /// All days after this one.
    After(Date),
    /// These days of every week.
    Weekdays(Vec<Weekday>),
    /// The days it says yes to.
    When(Rc<dyn Fn(Date) -> bool>),
}

impl CalendarMatcher {
    /// The days that `matches` says yes to.
    pub fn when(matches: impl Fn(Date) -> bool + 'static) -> Self {
        Self::When(Rc::new(matches))
    }

    fn matches(&self, date: Date) -> bool {
        match self {
            Self::Day(day) => *day == date,
            Self::Days(days) => days.contains(&date),
            Self::Range(range) => range.contains(date),
            Self::Before(day) => date < *day,
            Self::After(day) => date > *day,
            Self::Weekdays(days) => days.contains(&date.weekday()),
            Self::When(matches) => matches(date),
        }
    }
}

/// What is over the days of a month.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalendarCaption {
    /// Its name and year.
    #[default]
    Label,
    /// A list of months and a list of years.
    Dropdown,
    /// A list of months, and the year.
    DropdownMonths,
    /// The month, and a list of years.
    DropdownYears,
}

/// The words of a calendar, and on which day its weeks start. English if nothing else is said.
#[derive(Clone)]
pub struct CalendarLocale {
    /// The names of the months, from January.
    pub months: [SharedString; 12],
    /// The same in short, for the list of them.
    pub months_short: [SharedString; 12],
    /// The names of the days, from Sunday.
    pub weekdays: [SharedString; 7],
    /// The same in short, for the heads of the columns.
    pub weekdays_short: [SharedString; 7],
    /// The first day of a week.
    pub week_starts_on: Weekday,
    /// Which day of January is always in the first week of a year: 1, or 4 as ISO 8601 has it.
    pub first_week_contains: i8,
    /// Whether the year stands before the month.
    pub year_first: bool,
    /// The full name of a day, for assistive technology.
    pub long_date: fn(&Self, Date) -> String,
    /// "Today", before the name of the day.
    pub today: SharedString,
    /// "selected", after it.
    pub selected: SharedString,
    /// The button that goes a month back.
    pub previous: SharedString,
    /// The button that goes a month on.
    pub next: SharedString,
    /// The list of months.
    pub choose_month: SharedString,
    /// The list of years.
    pub choose_year: SharedString,
    /// The number of a week, before the number.
    pub week: SharedString,
    /// The column of these numbers.
    pub week_number: SharedString,
}

impl Default for CalendarLocale {
    fn default() -> Self {
        Self {
            months: [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ]
            .map(Into::into),
            months_short: [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ]
            .map(Into::into),
            weekdays: [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ]
            .map(Into::into),
            weekdays_short: ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].map(Into::into),
            week_starts_on: Weekday::Sunday,
            first_week_contains: 1,
            year_first: false,
            long_date: english,
            today: "Today".into(),
            selected: "selected".into(),
            previous: "Go to the Previous Month".into(),
            next: "Go to the Next Month".into(),
            choose_month: "Choose the Month".into(),
            choose_year: "Choose the Year".into(),
            week: "Week".into(),
            week_number: "Week Number".into(),
        }
    }
}

/// "Tuesday, January 20th, 2026"
fn english(locale: &CalendarLocale, date: Date) -> String {
    let day = date.day();
    let nth = match day {
        1 | 21 | 31 => "st",
        2 | 22 => "nd",
        3 | 23 => "rd",
        _ => "th",
    };
    let (weekday, month) = (locale.weekday(date.weekday()), locale.month(date));
    format!("{weekday}, {month} {day}{nth}, {}", date.year())
}

impl CalendarLocale {
    /// The name of a day.
    pub fn weekday(&self, day: Weekday) -> SharedString {
        named(&self.weekdays, day.to_sunday_zero_offset())
    }

    /// The name of the month `date` is in.
    pub fn month(&self, date: Date) -> SharedString {
        named(&self.months, date.month() - 1)
    }

    fn caption(&self, date: Date) -> SharedString {
        let (month, year) = (self.month(date), date.year());
        if self.year_first {
            format!("{year} {month}").into()
        } else {
            format!("{month} {year}").into()
        }
    }

    /// The first day of the week `date` is in.
    fn week_start(&self, date: Date) -> Date {
        let into = date.weekday().since(self.week_starts_on);
        date.saturating_sub(i64::from(into).days())
    }

    /// The number of that week in its year.
    fn week_of(&self, date: Date) -> i32 {
        let first = |year: i16| {
            Date::new(year, 1, self.first_week_contains)
                .map_or(Date::MIN, |date| self.week_start(date))
        };
        let next = date.year().checked_add(1).map(first);
        let start = match next {
            Some(next) if date >= next => next,
            _ if date >= first(date.year()) => first(date.year()),
            _ => first(date.year() - 1),
        };
        let days = start.until(date).map_or(0, |span| span.get_days());
        days / 7 + 1
    }
}

fn named(names: &[SharedString], ix: i8) -> SharedString {
    let name = usize::try_from(ix).ok().and_then(|ix| names.get(ix));
    name.cloned().unwrap_or_default()
}

/// What a day is just now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CalendarModifiers {
    /// It is today.
    pub today: bool,
    /// It is of the month before or after the one it stands in.
    pub outside: bool,
    /// It cannot be picked.
    pub disabled: bool,
    /// Its place is empty.
    pub hidden: bool,
    /// The keyboard is on it.
    pub focused: bool,
    /// It is picked.
    pub selected: bool,
    /// The first day of a range that has both.
    pub range_start: bool,
    /// The last one.
    pub range_end: bool,
    /// One between the two.
    pub range_middle: bool,
    /// The first of its row.
    first: bool,
    /// The last of its row.
    last: bool,
}

impl CalendarModifiers {
    fn single(self) -> bool {
        self.selected && !self.range_start && !self.range_end && !self.range_middle
    }
}

type OnSelect = Rc<dyn Fn(&CalendarSelection, &mut Window, &mut App)>;
type OnMonth = Rc<dyn Fn(&Date, &mut Window, &mut App)>;
type Format<T> = Rc<dyn Fn(T) -> AnyElement>;
type DayButton = Rc<dyn Fn(CalendarDayButton, &mut Window, &mut App) -> CalendarDayButton>;

/// What a press may pick, and which months there are.
#[derive(Clone, Default)]
struct Limits {
    required: bool,
    min: Option<u32>,
    max: Option<u32>,
    exclude_disabled: bool,
    disabled: Vec<CalendarMatcher>,
    hidden: Vec<CalendarMatcher>,
    /// The first day of the first month there is.
    start: Option<Date>,
    /// The last day of the last one.
    end: Option<Date>,
    stands: bool,
}

impl Limits {
    fn is_disabled(&self, date: Date) -> bool {
        self.disabled.iter().any(|days| days.matches(date))
    }

    fn is_hidden(&self, date: Date) -> bool {
        self.hidden.iter().any(|days| days.matches(date))
            || self.start.is_some_and(|start| date < start)
            || self.end.is_some_and(|end| date > end)
    }

    /// `month`, or the nearest one there is.
    fn within(&self, month: Date) -> Date {
        let month = month.first_of_month();
        let month = self.start.map_or(month, |start| month.max(start));
        self.end
            .map_or(month, |end| month.min(end.first_of_month()))
    }
}

/// How many months `to` is after `from`.
fn months_between(from: Date, to: Date) -> i32 {
    let of = |date: Date| i32::from(date.year()) * 12 + i32::from(date.month());
    of(to) - of(from)
}

fn add_months(date: Date, months: i32) -> Date {
    date.saturating_add(months.months())
}

/// What a calendar remembers from one frame to the next.
struct CalendarState {
    selection: CalendarSelection,
    /// The first month that is shown.
    month: Date,
    focus: FocusHandle,
    /// The day the keyboard is on, or was on last.
    at: Option<Date>,
    /// It is to have the keyboard as it comes.
    comes: bool,
}

/// Months of days, one of which, or some, can be picked.
///
/// shadcn: `Calendar`.
#[derive(IntoElement)]
pub struct Calendar {
    base: Div,
    id: ElementId,
    mode: CalendarMode,
    selected: Option<CalendarSelection>,
    default_selected: Option<CalendarSelection>,
    on_select: Option<OnSelect>,
    month: Option<Date>,
    default_month: Option<Date>,
    on_month_change: Option<OnMonth>,
    limits: Limits,
    count: usize,
    paged: bool,
    caption: CalendarCaption,
    variant: ButtonVariant,
    outside: bool,
    fixed_weeks: bool,
    week_numbers: bool,
    hides_navigation: bool,
    today: Option<Date>,
    locale: CalendarLocale,
    cell: Pixels,
    auto_focus: bool,
    format_caption: Option<Format<Date>>,
    format_weekday: Option<Format<Weekday>>,
    format_day: Option<Format<Date>>,
    format_week: Option<Format<i32>>,
    format_month: Option<Format<Date>>,
    format_year: Option<Format<Date>>,
    day_button: Option<DayButton>,
}
part!(Calendar, styled);

/// `$name`: what draws something in place of the calendar's own words.
macro_rules! formats {
    ($($(#[$doc:meta])* $name:ident($of:ty);)*) => {
        $(
            $(#[$doc])*
            pub fn $name<E: IntoElement>(mut self, format: impl Fn($of) -> E + 'static) -> Self {
                self.$name = Some(Rc::new(move |of| format(of).into_any_element()));
                self
            }
        )*
    };
}

impl Calendar {
    /// This month, to pick one day of.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div(),
            id: id.into(),
            mode: CalendarMode::Single,
            selected: None,
            default_selected: None,
            on_select: None,
            month: None,
            default_month: None,
            on_month_change: None,
            limits: Limits::default(),
            count: 1,
            paged: false,
            caption: CalendarCaption::Label,
            variant: ButtonVariant::Ghost,
            outside: true,
            fixed_weeks: false,
            week_numbers: false,
            hides_navigation: false,
            today: None,
            locale: CalendarLocale::default(),
            cell: CELL,
            auto_focus: false,
            format_caption: None,
            format_weekday: None,
            format_day: None,
            format_week: None,
            format_month: None,
            format_year: None,
            day_button: None,
        }
    }

    /// How much can be picked. What is [`selected`](Self::selected) says it too.
    pub fn mode(mut self, mode: CalendarMode) -> Self {
        self.mode = mode;
        self
    }

    /// What is picked: its owner keeps it. A day is of a calendar for one, a list of days of one
    /// for several, and a [`CalendarRange`] of one for a range.
    pub fn selected(mut self, selected: impl Into<CalendarSelection>) -> Self {
        let selected = selected.into();
        self.mode = selected.mode();
        self.selected = Some(selected);
        self
    }

    /// This is picked at first, and it keeps by itself what is picked after.
    pub fn default_selected(mut self, selected: impl Into<CalendarSelection>) -> Self {
        let selected = selected.into();
        self.mode = selected.mode();
        self.default_selected = Some(selected);
        self
    }

    /// What is told what is to be picked.
    pub fn on_select(
        mut self,
        tell: impl Fn(&CalendarSelection, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(tell));
        self
    }

    /// Something has to be picked: the last day cannot be let go.
    pub fn required(mut self, required: bool) -> Self {
        self.limits.required = required;
        self
    }

    /// The fewest days that can be picked, or that a range goes on for.
    pub fn min(mut self, min: u32) -> Self {
        self.limits.min = Some(min);
        self
    }

    /// The most.
    pub fn max(mut self, max: u32) -> Self {
        self.limits.max = Some(max);
        self
    }

    /// These days cannot be picked. Said again, those cannot either.
    pub fn disabled(mut self, days: CalendarMatcher) -> Self {
        self.limits.disabled.push(days);
        self
    }

    /// A range does not go over a day that cannot be picked: it starts anew after it.
    pub fn exclude_disabled(mut self, exclude: bool) -> Self {
        self.limits.exclude_disabled = exclude;
        self
    }

    /// These days are not shown.
    pub fn hidden(mut self, days: CalendarMatcher) -> Self {
        self.limits.hidden.push(days);
        self
    }

    /// The month that is shown, any day of it: its owner keeps it.
    pub fn month(mut self, month: Date) -> Self {
        self.month = Some(month);
        self
    }

    /// The month that is shown at first, if not this one.
    pub fn default_month(mut self, month: Date) -> Self {
        self.default_month = Some(month);
        self
    }

    /// What is told the first day of the month that is to be shown.
    pub fn on_month_change(
        mut self,
        tell: impl Fn(&Date, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_month_change = Some(Rc::new(tell));
        self
    }

    /// The first month there is, any day of it.
    pub fn start_month(mut self, month: Date) -> Self {
        self.limits.start = Some(month.first_of_month());
        self
    }

    /// The last month there is, any day of it.
    pub fn end_month(mut self, month: Date) -> Self {
        self.limits.end = Some(month.last_of_month());
        self
    }

    /// How many months it shows.
    pub fn number_of_months(mut self, count: usize) -> Self {
        self.count = count.max(1);
        self
    }

    /// Its arrows go on by as many months as it shows, and not by one.
    pub fn paged_navigation(mut self, paged: bool) -> Self {
        self.paged = paged;
        self
    }

    /// What is over the days.
    pub fn caption_layout(mut self, caption: CalendarCaption) -> Self {
        self.caption = caption;
        self
    }

    /// What its arrows look like.
    pub fn button_variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Whether the days before and after the month fill its first and its last week.
    pub fn show_outside_days(mut self, shows: bool) -> Self {
        self.outside = shows;
        self
    }

    /// Six weeks for every month, so that it does not change its height.
    pub fn fixed_weeks(mut self, fixed: bool) -> Self {
        self.fixed_weeks = fixed;
        self
    }

    /// The number of each week before it.
    pub fn show_week_number(mut self, shows: bool) -> Self {
        self.week_numbers = shows;
        self
    }

    /// It has no arrows.
    pub fn hide_navigation(mut self, hides: bool) -> Self {
        self.hides_navigation = hides;
        self
    }

    /// The month cannot be changed.
    pub fn disable_navigation(mut self, stands: bool) -> Self {
        self.limits.stands = stands;
        self
    }

    /// Which day is today, if not the one the clock says.
    pub fn today(mut self, today: Date) -> Self {
        self.today = Some(today);
        self
    }

    /// Its words, and the first day of a week.
    pub fn locale(mut self, locale: CalendarLocale) -> Self {
        self.locale = locale;
        self
    }

    /// `--cell-size`: how wide and high a day is.
    pub fn cell_size(mut self, size: impl Into<Pixels>) -> Self {
        self.cell = size.into();
        self
    }

    /// It takes the keyboard as it comes.
    pub fn auto_focus(mut self, auto_focus: bool) -> Self {
        self.auto_focus = auto_focus;
        self
    }

    formats! {
        /// What is over a month in place of its name and year.
        format_caption(Date);
        /// What is over a column of days in place of the day's name.
        format_weekday(Weekday);
        /// What a day shows in place of its number.
        format_day(Date);
        /// What is before a week in place of its number.
        format_week(i32);
        /// What a caption with lists shows in place of the month's short name.
        format_month(Date);
        /// The same in place of the year.
        format_year(Date);
    }

    /// `components={{ DayButton }}`: changes the button of a day, or puts more in it.
    pub fn day_button(
        mut self,
        change: impl Fn(CalendarDayButton, &mut Window, &mut App) -> CalendarDayButton + 'static,
    ) -> Self {
        self.day_button = Some(Rc::new(change));
        self
    }
}

/// A calendar as it is drawn now.
#[derive(Clone)]
struct Shown {
    state: Entity<CalendarState>,
    limits: Rc<Limits>,
    locale: Rc<CalendarLocale>,
    /// The first day of each month that is shown.
    months: Rc<[Date]>,
    selection: CalendarSelection,
    /// Its owner does not keep the month, or what is picked.
    keeps_month: bool,
    keeps_selection: bool,
    today: Date,
    on_select: Option<OnSelect>,
    on_month_change: Option<OnMonth>,
}

impl Shown {
    fn go_to(&self, month: Date, window: &mut Window, cx: &mut App) {
        if self.limits.stands {
            return;
        }
        let month = self.limits.within(month);
        if self.keeps_month {
            self.state.update(cx, |state, cx| {
                state.month = month;
                cx.notify();
            });
        }
        if let Some(tell) = &self.on_month_change {
            tell(&month, window, cx);
        }
    }

    fn pick(&self, date: Date, window: &mut Window, cx: &mut App) {
        // The keyboard goes on from here, once it comes.
        self.state.update(cx, |state, cx| {
            state.at = Some(date);
            cx.notify();
        });
        let now = if self.keeps_selection {
            self.state.read(cx).selection.clone()
        } else {
            self.selection.clone()
        };
        let Some(next) = now.pressed(date, &self.limits) else {
            return;
        };
        if self.keeps_selection {
            let next = next.clone();
            self.state.update(cx, |state, _| state.selection = next);
        }
        if let Some(tell) = &self.on_select {
            tell(&next, window, cx);
        }
    }

    fn shows(&self, date: Date) -> bool {
        self.months.contains(&date.first_of_month())
    }

    /// Whether the keyboard can stand on `date`.
    fn takes(&self, date: Date) -> bool {
        self.shows(date) && !self.limits.is_disabled(date) && !self.limits.is_hidden(date)
    }

    /// The day Tab comes to: where the keyboard was, else a picked one, else today, else the first
    /// that can be picked.
    fn target(&self, at: Option<Date>) -> Option<Date> {
        let days = || {
            self.months.iter().flat_map(|month| {
                let last = month.last_of_month();
                month.series(1.day()).take_while(move |day| *day <= last)
            })
        };
        at.filter(|day| self.takes(*day))
            .or_else(|| days().find(|day| self.selection.contains(*day) && self.takes(*day)))
            .or_else(|| Some(self.today).filter(|day| self.takes(*day)))
            .or_else(|| days().find(|day| self.takes(*day)))
    }

    /// Where a key takes the keyboard from the day `from`.
    fn moved(&self, key: &str, shift: bool, rtl: bool, from: Date) -> Option<Date> {
        let (back, on) = if rtl {
            ("right", "left")
        } else {
            ("left", "right")
        };
        let sign = if key == back || ["up", "pageup", "home"].contains(&key) {
            -1
        } else {
            1
        };
        let step = |date: Date| match key {
            _ if (key == back || key == on) && !shift => date.saturating_add(sign.days()),
            _ if key == back || key == on => add_months(date, sign),
            "up" | "down" if shift => add_months(date, sign * 12),
            "up" | "down" => date.saturating_add((sign * 7).days()),
            "pageup" | "pagedown" if shift => add_months(date, sign * 12),
            "pageup" | "pagedown" => add_months(date, sign),
            "home" => self.locale.week_start(date),
            _ => self.locale.week_start(date).saturating_add(6.days()),
        };
        let known = ["up", "down", "pageup", "pagedown", "home", "end"];
        if key != back && key != on && !known.contains(&key) {
            return None;
        }
        let mut date = from;
        for _ in 0..PASSED {
            let next = match (sign < 0, self.limits.start, self.limits.end) {
                (true, Some(start), _) => step(date).max(start),
                (false, _, Some(end)) => step(date).min(end),
                _ => step(date),
            };
            if !self.limits.is_disabled(next) && !self.limits.is_hidden(next) {
                return (!self.limits.stands || self.shows(next)).then_some(next);
            }
            if next == date {
                break;
            }
            date = next;
        }
        None
    }

    fn on_key(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
        let (focused, at) = {
            let state = self.state.read(cx);
            (state.focus.is_focused(window), state.at)
        };
        let keys = event.keystroke.modifiers;
        if !focused || keys.control || keys.alt || keys.platform || keys.function {
            return;
        }
        let rtl = LayoutDirection::global(cx).is_rtl();
        let Some(from) = self.target(at) else { return };
        let Some(to) = self.moved(&event.keystroke.key, keys.shift, rtl, from) else {
            return;
        };
        cx.stop_propagation();
        window.prevent_default();
        self.state.update(cx, |state, cx| {
            state.at = Some(to);
            cx.notify();
        });
        if !self.shows(to) {
            self.go_to(to, window, cx);
        }
    }
}

impl Calendar {
    /// The months that are shown from `first` on.
    fn months(&self, first: Date) -> Vec<Date> {
        let last = self.limits.end;
        (0..self.count)
            .filter_map(|ix| i32::try_from(ix).ok())
            .map(|ix| add_months(first, ix))
            .take_while(|month| last.is_none_or(|last| *month <= last))
            .collect()
    }

    /// The month its arrows go to, if there is one: `by` is 1 or -1.
    fn neighbor(&self, first: Date, by: i32) -> Option<Date> {
        if self.limits.stands {
            return None;
        }
        let count = i32::try_from(self.count).unwrap_or(1);
        let there = if by < 0 {
            let start = self.limits.start;
            start.is_none_or(|start| months_between(start, first) > 0)
        } else {
            let end = self.limits.end;
            end.is_none_or(|end| months_between(first, end) >= count)
        };
        let step = if self.paged { count } else { 1 };
        there.then(|| add_months(first, by * step))
    }

    /// The days of a month in rows of a week.
    fn weeks(&self, month: Date) -> Vec<Vec<Date>> {
        let first = self.locale.week_start(month);
        let last = self.locale.week_start(month.last_of_month());
        let count = if self.fixed_weeks {
            6
        } else {
            days_between(first, last) / 7 + 1
        };
        (0..count)
            .map(|week| {
                let start = first.saturating_add((i64::from(week) * 7).days());
                (0..7)
                    .map(|day: i64| start.saturating_add(day.days()))
                    .collect()
            })
            .collect()
    }

    fn arrow(&self, by: i32, to: Option<Date>, shown: &Shown, cx: &App) -> Button {
        let rtl = LayoutDirection::global(cx).is_rtl();
        let back = by < 0;
        let (name, label) = if back {
            ("calendar-previous", &self.locale.previous)
        } else {
            ("calendar-next", &self.locale.next)
        };
        let shown = shown.clone();
        // `size-(--cell-size) p-0 select-none aria-disabled:opacity-50`
        Button::new(name)
            .variant(self.variant)
            .size(ButtonSize::Icon)
            .w(self.cell)
            .h(self.cell)
            // `rtl:**:[.rdp-button_next>svg]:rotate-180`
            .icon(if back == rtl {
                IconName::ChevronRight
            } else {
                IconName::ChevronLeft
            })
            .accessibility_label(label.clone())
            .disabled(to.is_none())
            .debug_selector(move || name.into())
            .on_click(move |_, window, cx| {
                if let Some(to) = to {
                    shown.go_to(to, window, cx);
                }
            })
    }

    /// `caption_label` with a list under it.
    fn list(
        &self,
        name: &'static str,
        month: Date,
        shown: &Shown,
        options: impl Iterator<Item = (SharedString, Date)>,
        words: AnyElement,
    ) -> Div {
        let (labels, dates): (Vec<_>, Vec<_>) = options.unzip();
        let first = self.limits.start;
        let last = self.limits.end;
        let is_there = |date: &Date| {
            first.is_none_or(|first| *date >= first) && last.is_none_or(|last| *date <= last)
        };
        let months = name == "calendar-months";
        let options: Vec<_> = labels
            .into_iter()
            .zip(&dates)
            .map(|(label, date)| SelectOption::new(label).disabled(months && !is_there(date)))
            .collect();
        let shown = shown.clone();
        // How far this month is from the first one that is shown.
        let from_first = shown
            .months
            .first()
            .map_or(0, |first| months_between(*first, month));
        let select = Select::new(name)
            .in_text()
            .options(options)
            .selected(dates.iter().position(|date| *date == month))
            .value(words)
            .disabled(self.limits.stands)
            .accessibility_label(if months {
                self.locale.choose_month.clone()
            } else {
                self.locale.choose_year.clone()
            })
            .on_change(move |ix, window, cx| {
                if let Some(date) = dates.get(*ix) {
                    shown.go_to(add_months(*date, -from_first), window, cx);
                }
            });
        div().debug_selector(move || name.into()).child(select)
    }

    fn caption(&self, month: Date, shown: &Shown) -> AnyElement {
        let locale = &self.locale;
        let words = |format: &Option<Format<Date>>, words: SharedString| match format {
            Some(format) => format(month),
            None => words.into_any_element(),
        };
        if self.caption == CalendarCaption::Label {
            // `font-medium select-none text-sm`
            return words(&self.format_caption, locale.caption(month));
        }
        let short = |date: Date| named(&locale.months_short, date.month() - 1);
        let months = words(&self.format_month, short(month));
        let months = if self.caption == CalendarCaption::DropdownYears {
            months
        } else {
            let of = |ix| Date::new(month.year(), ix, 1).ok();
            let options = (1..=12).filter_map(of).map(|date| (short(date), date));
            self.list("calendar-months", month, shown, options, months)
                .into_any_element()
        };
        let year = |date: Date| SharedString::from(date.year().to_string());
        let years = words(&self.format_year, year(month));
        let years = match (self.limits.start, self.limits.end) {
            (Some(first), Some(last)) if self.caption != CalendarCaption::DropdownMonths => {
                let options = (first.year()..=last.year())
                    .filter_map(|year| Date::new(year, month.month(), 1).ok())
                    .map(|date| (year(date), date));
                self.list("calendar-years", month, shown, options, years)
                    .into_any_element()
            }
            _ => years,
        };
        let controls = if locale.year_first {
            [years, months]
        } else {
            [months, years]
        };
        // `flex h-(--cell-size) w-full items-center justify-center gap-1.5 text-sm font-medium`
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(rem(0.375))
            .children(controls)
            .into_any_element()
    }

    fn modifiers(&self, date: Date, month: Date, shown: &Shown) -> CalendarModifiers {
        let outside = date.first_of_month() != month;
        let mut is = CalendarModifiers {
            today: date == shown.today,
            outside,
            disabled: self.limits.is_disabled(date),
            hidden: outside && !self.outside || self.limits.is_hidden(date),
            selected: shown.selection.contains(date),
            ..CalendarModifiers::default()
        };
        if let Some(CalendarRange { from, to: Some(to) }) = shown.selection.range() {
            is.range_start = date == from;
            is.range_end = date == to;
            is.range_middle = is.selected && !is.range_start && !is.range_end;
        }
        is
    }

    /// The days of a month and the names over them.
    fn month_grid(
        &self,
        month: Date,
        shown: &Shown,
        target: Option<(Date, FocusHandle)>,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let c = colors(cx).clone();
        let (cell, corner) = (self.cell, tokens::rounded_md(cx));
        // `text-[0.8rem] font-normal text-muted-foreground select-none`
        let small = |words: Div| {
            words
                .text_size(rem(0.8))
                .line_height(relative(1.5))
                .text_center()
                .text_color(c.muted_foreground)
        };
        let first = self.locale.week_starts_on;
        let names = (0..7_i8).map(|ix| {
            let day = first.wrapping_add(ix);
            let short = named(&self.locale.weekdays_short, day.to_sunday_zero_offset());
            let words = match &self.format_weekday {
                Some(format) => format(day),
                None => short.into_any_element(),
            };
            small(div())
                .id(("calendar-weekday", ix.unsigned_abs() as usize))
                .role(Role::ColumnHeader)
                .aria_label(self.locale.weekday(day))
                .debug_selector(move || format!("calendar-weekday {}", day.to_sunday_zero_offset()))
                .flex_1()
                .min_w(px(0.))
                .rounded(corner)
                .child(words)
        });
        // The keyboard's ring is over the days around it, and its place is known by then.
        let ringed = Rc::new(Ringed::new(None));
        // `flex w-full mt-2`
        let mut weeks = Vec::new();
        for (row, week) in self.weeks(month).into_iter().enumerate() {
            let number = self.week_numbers.then(|| {
                let number = week.first().map_or(0, |day| self.locale.week_of(*day));
                let words = match &self.format_week {
                    Some(format) => format(number),
                    None => SharedString::from(format!("{number:02}")).into_any_element(),
                };
                // `<div className="flex size-(--cell-size) items-center justify-center text-center">`
                small(div())
                    .id("calendar-week-number")
                    .role(Role::RowHeader)
                    .aria_label(format!("{} {number}", self.locale.week))
                    .debug_selector(move || format!("calendar-week-number {number}"))
                    .flex()
                    .flex_none()
                    .size(cell)
                    .items_center()
                    .justify_center()
                    .child(words)
            });
            let mut days = Vec::new();
            for (ix, date) in week.into_iter().enumerate() {
                let mut is = self.modifiers(date, month, shown);
                (is.first, is.last) = (ix == 0, ix == 6);
                let target = target
                    .as_ref()
                    .filter(|(day, _)| *day == date && !is.outside);
                is.focused = target.is_some_and(|(_, focus)| focus.is_focused(window));
                let focus = target.map(|(_, focus)| focus);
                days.push(self.day(date, is, focus, shown, &ringed, window, cx));
            }
            weeks.push(
                div()
                    .id(("calendar-week", row))
                    .role(Role::Row)
                    .debug_selector(move || format!("calendar-week {row}"))
                    .mt(rem(0.5))
                    .w_full()
                    .flex()
                    .flex_row_dir(cx)
                    .children(number)
                    .children(days),
            );
        }
        let ring = c.ring.opacity(0.5);
        div()
            .id("calendar-grid")
            .role(Role::Grid)
            .aria_label(self.locale.caption(month))
            .relative()
            .w_full()
            .child(
                div()
                    .id("calendar-weekdays")
                    .role(Role::Row)
                    .w_full()
                    .flex()
                    .flex_row_dir(cx)
                    // `w-(--cell-size) select-none`
                    .children(self.week_numbers.then(|| {
                        div()
                            .id("calendar-week-numbers")
                            .role(Role::ColumnHeader)
                            .aria_label(self.locale.week_number.clone())
                            .flex_none()
                            .w(cell)
                    }))
                    .children(names),
            )
            .children(weeks)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        if let Some((bounds, outline)) = ringed.get() {
                            tokens::paint_ring(bounds, RING, ring, outline, window);
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
    }

    /// A day in its place.
    #[expect(
        clippy::too_many_arguments,
        reason = "what a day is, and what it is in"
    )]
    fn day(
        &self,
        date: Date,
        is: CalendarModifiers,
        focus: Option<&FocusHandle>,
        shown: &Shown,
        ringed: &Rc<Ringed>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let c = colors(cx).clone();
        let corner = tokens::rounded_md(cx);
        let rtl = LayoutDirection::global(cx).is_rtl();
        // `group/day relative aspect-square h-full w-full rounded-(--cell-radius) p-0 text-center`
        let cell = div()
            .id(SharedString::from(format!("calendar-cell {date}")))
            .role(Role::GridCell)
            .aria_selected(is.selected)
            .relative()
            .flex_1()
            .min_w(self.cell)
            .aspect_square()
            .debug_selector(move || format!("calendar-cell {date}"));
        // `invisible`
        if is.hidden {
            return cell.into_any_element();
        }
        let ends = is.range_start || is.range_end;
        // The strip of ground under the side of a range's end that the range goes on from.
        let strip = |at_right: bool| {
            // `after:absolute after:inset-y-0 after:right-0 after:w-4 after:bg-muted`
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(UNDER.min(self.cell))
                .bg(c.muted)
                .map(|strip| {
                    if at_right != rtl {
                        strip.right_0()
                    } else {
                        strip.left_0()
                    }
                })
        };
        let mut label = (self.locale.long_date)(&self.locale, date);
        if is.today {
            label = format!("{}, {label}", self.locale.today);
        }
        if is.selected {
            label = format!("{label}, {}", self.locale.selected);
        }
        let outline = Outline::of_corners(corners(is, rtl, cx));
        let mut button = CalendarDayButton::new(date, is)
            .accessibility_label(label)
            .on_click({
                let shown = shown.clone();
                move |_, window, cx| shown.pick(date, window, cx)
            });
        button = match focus {
            Some(focus) => button.track_focus(focus),
            None => button.tab_stop(false),
        };
        button = match &self.format_day {
            Some(format) => button.child(format(date)),
            None => button.child(SharedString::from(date.day().to_string())),
        };
        if let Some(change) = &self.day_button {
            button = change(button, window, cx);
        }
        // `isolate z-0 bg-muted` of a range's ends; `bg-muted text-foreground
        // data-[selected=true]:rounded-none` of today
        let round = ends && !is.today || is.today && !is.selected;
        cell.when(ends || is.today, |cell| cell.bg(c.muted))
            .when(round, |cell| cell.rounded(corner))
            .when(is.outside || is.disabled, |cell| {
                cell.text_color(c.muted_foreground)
            })
            .when(is.disabled, |cell| cell.opacity(0.5))
            .when(is.range_start, |cell| {
                cell.child(strip(true).debug_selector(move || format!("calendar-start {date}")))
            })
            .when(is.range_end, |cell| {
                cell.child(strip(false).debug_selector(move || format!("calendar-end {date}")))
            })
            .child(button)
            .when(is.focused, |cell| {
                let ringed = ringed.clone();
                cell.child(
                    canvas(
                        move |bounds, _, _| ringed.set(Some((bounds, outline))),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .into_any_element()
    }
}

/// The corners of a day's button, from the top left one: a range is one bar from day to day, cut
/// at the ends of a week.
fn corners(is: CalendarModifiers, rtl: bool, cx: &App) -> [Pixels; 4] {
    let cell = tokens::rounded_md(cx);
    let rest = if is.range_middle {
        px(0.)
    } else if is.range_start || is.range_end {
        cell
    } else {
        // The button's own `rounded-lg`.
        tokens::rounded_lg(cx)
    };
    // `[&:first-child[data-selected=true]_button]:rounded-l-(--cell-radius)`, and of the last the
    // other side
    let start = if is.selected && is.first { cell } else { rest };
    let end = if is.selected && is.last { cell } else { rest };
    let (left, right) = if rtl { (end, start) } else { (start, end) };
    [left, right, right, left]
}

impl RenderOnce for Calendar {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let today = self
            .today
            .unwrap_or_else(|| jiff::ZonedDateTime::now().date());
        // `startMonth` and `endMonth` of a list of years that names neither.
        if matches!(
            self.caption,
            CalendarCaption::Dropdown | CalendarCaption::DropdownYears
        ) {
            let first = add_months(today, -100 * 12).first_of_year();
            self.limits.start.get_or_insert(first);
            self.limits.end.get_or_insert(today.last_of_year());
        }
        let first = self.month.or(self.default_month).unwrap_or(today);
        // The months it shows end with the last there is.
        let last_first = self.limits.end.map(|end| {
            let count = i32::try_from(self.count).unwrap_or(1);
            add_months(end.first_of_month(), 1 - count)
        });
        let fits = |month: Date| {
            let month = month.first_of_month();
            let end = self.limits.end;
            let month = match (end, last_first) {
                (Some(end), Some(first)) if month > end => first,
                _ => month,
            };
            self.limits.start.map_or(month, |start| month.max(start))
        };
        let picked = self.default_selected.take();
        let (mode, auto_focus) = (self.mode, self.auto_focus);
        let state = window.use_keyed_state(
            (self.id.clone(), "calendar"),
            cx,
            |_, cx: &mut Context<CalendarState>| CalendarState {
                selection: picked.unwrap_or_else(|| CalendarSelection::nothing(mode)),
                month: fits(first),
                focus: cx.focus_handle(),
                at: None,
                comes: auto_focus,
            },
        );
        let (first, at, focus, own) = {
            let state = state.read(cx);
            let month = fits(self.month.unwrap_or(state.month));
            (
                month,
                state.at,
                state.focus.clone(),
                state.selection.clone(),
            )
        };
        let selection = self.selected.clone().unwrap_or(if own.mode() == mode {
            own
        } else {
            CalendarSelection::nothing(mode)
        });
        let shown = Shown {
            limits: Rc::new(self.limits.clone()),
            locale: Rc::new(self.locale.clone()),
            months: self.months(first).into(),
            selection,
            keeps_month: self.month.is_none(),
            keeps_selection: self.selected.is_none(),
            today,
            on_select: self.on_select.clone(),
            on_month_change: self.on_month_change.clone(),
            state,
        };
        let target = shown.target(at).map(|day| (day, focus));
        if let Some((_, focus)) = &target
            && shown.state.read(cx).comes
        {
            let focus = focus.clone();
            // Said once: nobody is told.
            #[cfg_attr(dylint_lib = "lints", allow(entity_update_in_render))]
            shown.state.update(cx, |state, _| state.comes = false);
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }

        let mut months = Vec::new();
        for (ix, month) in shown.months.clone().iter().copied().enumerate() {
            let caption = self.caption(month, &shown);
            let days = self.month_grid(month, &shown, target.clone(), window, cx);
            // `flex w-full flex-col gap-4`
            months.push(
                div()
                    // By its place: with another month its lists stay, and the keyboard at them.
                    .id(("calendar-month", ix))
                    .debug_selector(move || format!("calendar-month {}", month.strftime("%Y-%m")))
                    .flex()
                    .flex_1()
                    .flex_col()
                    .gap(rem(1.))
                    .child(
                        // `flex h-(--cell-size) w-full items-center justify-center
                        // px-(--cell-size)`, and of the words in it `text-sm font-medium`
                        div()
                            .debug_selector(|| "calendar-caption".into())
                            .flex()
                            .h(self.cell)
                            .w_full()
                            .items_center()
                            .justify_center()
                            .px(self.cell)
                            .text_size(TEXT_SM.0)
                            .line_height(TEXT_SM.1)
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .child(caption),
                    )
                    .child(days),
            );
        }
        // `absolute inset-x-0 top-0 flex w-full items-center justify-between gap-1`
        let arrows = (!self.hides_navigation).then(|| {
            let back = self.arrow(-1, self.neighbor(first, -1), &shown, cx);
            let on = self.arrow(1, self.neighbor(first, 1), &shown, cx);
            // Beside each other and not over the lists between them.
            [(back, true), (on, false)].map(|(arrow, at_start)| {
                div()
                    .absolute()
                    .top_0()
                    .map(|place| {
                        if at_start != LayoutDirection::global(cx).is_rtl() {
                            place.left_0()
                        } else {
                            place.right_0()
                        }
                    })
                    .child(arrow)
            })
        });
        let wide = tokens::is_wide(window, 48.);
        let ground = current::<OnSurface>().is_none();
        let keys = shown.clone();
        // `group/calendar w-fit bg-background p-2 in-data-[slot=card-content]:bg-transparent
        // in-data-[slot=popover-content]:bg-transparent`
        dressed(self.base, |base| {
            base.flex_none()
                .p(rem(0.5))
                .when(ground, |base| base.bg(colors(cx).background))
        })
        .id(self.id)
        .role(Role::Group)
        .on_key_down(move |event, window, cx| keys.on_key(event, window, cx))
        .child(
            // `relative flex flex-col gap-4 md:flex-row`
            div()
                .relative()
                .flex()
                .gap(rem(1.))
                .map(|months| {
                    if wide {
                        months.flex_row_dir(cx)
                    } else {
                        months.flex_col()
                    }
                })
                // Before the months, as Tab comes to them first.
                .children(arrows.into_iter().flatten())
                .children(months),
        )
    }
}

/// The button of a day in a [`Calendar`], which [`Calendar::day_button`] may change.
///
/// shadcn: `CalendarDayButton`.
#[derive(IntoElement)]
pub struct CalendarDayButton {
    base: Button,
    date: Date,
    is: CalendarModifiers,
    children: SmallVec<[AnyElement; 1]>,
    hover: StyleRefinement,
}
part!(CalendarDayButton, children);

impl CalendarDayButton {
    fn new(date: Date, is: CalendarModifiers) -> Self {
        Self {
            base: Button::new(SharedString::from(format!("calendar-day {date}")))
                .ghost()
                .size(ButtonSize::Icon)
                .disabled(is.disabled)
                .debug_selector(move || format!("calendar-day {date}")),
            date,
            is,
            children: SmallVec::new(),
            hover: StyleRefinement::default(),
        }
    }

    /// Which day it is.
    pub fn date(&self) -> Date {
        self.date
    }

    /// What the day is just now.
    pub fn modifiers(&self) -> CalendarModifiers {
        self.is
    }

    /// `[&>span]:text-xs [&>span]:opacity-70`: a few small words under its number.
    pub fn note(mut self, note: impl IntoElement) -> Self {
        let note = div()
            .text_size(TEXT_XS.0)
            .line_height(TEXT_XS.0)
            .opacity(0.7)
            .child(note);
        self.children.push(note.into_any_element());
        self
    }

    /// The name assistive technology reads.
    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.base = self.base.accessibility_label(label);
        self
    }

    /// How it looks under the pointer, over what shadcn gives it there.
    pub fn hover(mut self, style: impl FnOnce(StyleRefinement) -> StyleRefinement) -> Self {
        self.hover = style(self.hover);
        self
    }

    fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.base = self.base.track_focus(focus);
        self
    }

    fn tab_stop(mut self, tab_stop: bool) -> Self {
        self.base = self.base.tab_stop(tab_stop);
        self
    }

    fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.base = self.base.on_click(handler);
        self
    }
}

impl RenderOnce for CalendarDayButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = colors(cx).clone();
        let (is, dark) = (self.is, tokens::is_dark(cx));
        let rtl = LayoutDirection::global(cx).is_rtl();
        let [top_left, top_right, bottom_right, bottom_left] = corners(is, rtl, cx);
        // `dark:hover:bg-muted/50`, which holds against the fill of a picked day, and
        // `dark:hover:text-foreground`
        let hover = c.muted.opacity(0.5);
        let picked = if is.single() || is.range_start || is.range_end {
            // `data-[selected-single=true]:bg-primary
            // data-[selected-single=true]:text-primary-foreground`, and of a range's ends the same
            Some((c.primary, c.primary_foreground))
        } else if is.range_middle {
            // `data-[range-middle=true]:bg-muted data-[range-middle=true]:text-foreground`
            Some((c.muted, c.foreground))
        } else {
            None
        };
        let own_hover = self.hover;
        // `relative isolate z-10 flex aspect-square size-auto w-full min-w-(--cell-size) flex-col
        // gap-1 border-0 leading-none font-normal`
        dressed(self.base, |button| {
            button
                .w_full()
                .h_full()
                .flex_col()
                .gap(rem(0.25))
                .border_0()
                .line_height(TEXT_SM.0)
                .font_weight(FontWeight::NORMAL)
                .rounded_tl(top_left)
                .rounded_tr(top_right)
                .rounded_br(bottom_right)
                .rounded_bl(bottom_left)
        })
        .ringless()
        .when_some(picked, |button, (fill, text)| {
            button.colors(fill, if dark { hover } else { fill }, text)
        })
        .hover(|style| {
            use gpui_kit::base::StyledExt as _;
            let style = if dark && picked.is_some() {
                style.text_color(c.foreground)
            } else {
                style
            };
            style.refine_style(&own_hover)
        })
        .children(self.children)
    }
}
