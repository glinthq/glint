//! The interface language every UI crate draws in.
//!
//! It is app-wide, as the theme is: `glint-app` resolves the `locale` setting and
//! the system's languages into one [`Locale`] and sets it here; a view reads it with
//! [`locale`] when it draws, and passes it to `glint_l10n::tr!`. Pure code takes a
//! `Locale` as a parameter instead.

use gpui_kit::{App, Global};

pub use glint_l10n::Locale;

struct Current(Locale);

impl Global for Current {}

/// The interface language (English until one is set).
pub fn locale(cx: &App) -> Locale {
    cx.try_global::<Current>()
        .map(|current| current.0)
        .unwrap_or_default()
}

/// Makes `locale` the interface language. Windows draw in it from their next frame;
/// the app refreshes them.
pub fn set_locale(locale: Locale, cx: &mut App) {
    cx.set_global(Current(locale));
}
