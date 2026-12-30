//! Lists the extensions Glint can see and reads every color theme and icon
//! theme they contribute, reporting what fails.
//!
//! ```text
//! cargo run -p glint-extensions --example scan [glint-extensions-dir]
//! ```

use std::path::PathBuf;

use glint_extensions::{IconTheme, color_theme, other_editors, scan};

fn main() {
    let glint = std::env::args().nth(1).map(PathBuf::from);
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .expect("a home folder");
    let others = other_editors(&home);
    for (source, dir) in &others {
        println!("{}: {}", source.label(), dir.display());
    }
    let extensions = scan(glint.as_deref(), &others);
    let (mut themes, mut icons, mut failed) = (0, 0, 0);
    for extension in &extensions {
        let m = &extension.manifest;
        if m.themes.is_empty() && m.icon_themes.is_empty() {
            continue;
        }
        println!(
            "{} {} ({}){}",
            m.id,
            m.version,
            extension.source.label(),
            if m.has_code { " [code]" } else { "" }
        );
        for contribution in &m.themes {
            match color_theme::read(contribution) {
                Ok(theme) => {
                    themes += 1;
                    println!(
                        "  theme {:?}: {} colors, {} rules, {}",
                        contribution.label,
                        theme.colors.len(),
                        theme.token_colors.len(),
                        if theme.light == Some(true) {
                            "light"
                        } else {
                            "dark"
                        }
                    );
                }
                Err(error) => {
                    failed += 1;
                    println!("  theme {:?}: {error}", contribution.label);
                }
            }
        }
        for contribution in &m.icon_themes {
            match IconTheme::read(contribution) {
                Ok(theme) => {
                    icons += 1;
                    let rs = theme.file("main.rs", Some("rust"), false);
                    println!(
                        "  icons {:?}: {} icons, main.rs -> {:?}",
                        contribution.label,
                        theme.len(),
                        rs.map(|path| path.file_name().map(|n| n.to_owned()))
                    );
                }
                Err(error) => {
                    failed += 1;
                    println!("  icons {:?}: {error}", contribution.label);
                }
            }
        }
    }
    println!(
        "{} extensions, {themes} color themes, {icons} icon themes, {failed} failed",
        extensions.len()
    );
}
