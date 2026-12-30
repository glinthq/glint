//! The Russian titles of the commands that ⇧⌘P lists. A command added to `commands.rs` needs its
//! Russian title in the same change.

use glint_l10n::{Locale, check};
use glint_settings::Platform;
use glint_settings::commands::{CommandRegistry, platform_title};

/// Every command of ⇧⌘P has its title, in each system's words, and its category's. No title is left
/// for a command that was renamed or removed: it would never show.
#[test]
fn every_palette_command_is_russian() {
    let registry = CommandRegistry::global();
    let mut wrong = Vec::new();
    for info in registry.palette_commands() {
        let (id, title) = (&info.id, &info.title);
        if !check::has_command(Locale::Ru, id) {
            wrong.push(format!("{id} ({title:?}) has none"));
        }
        for platform in Platform::ALL {
            if let Some(english) = platform_title(id, platform)
                && english != title
                && !check::has_platform_title(Locale::Ru, id, english)
            {
                wrong.push(format!("{id} has none on {platform} ({english:?})"));
            }
        }
        if !check::has_category(Locale::Ru, info.category.name()) {
            wrong.push(format!("the category {:?} has none", info.category.name()));
        }
    }
    let translated = check::command_ids(Locale::Ru).into_iter();
    let stale = translated.filter(|id| !registry.contains(id));
    wrong.extend(stale.map(|id| format!("{id} is no command")));
    wrong.sort();
    wrong.dedup();
    assert!(
        wrong.is_empty(),
        "the Russian titles, in crates/glint-l10n/src/ru/commands.rs:\n{}",
        wrong.join("\n")
    );
}
