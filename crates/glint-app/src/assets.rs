//! The application's one asset source: [`glint_tools::Assets`] (which already serves
//! [`glint_ui::Assets`]: GPUI Kit's default Lucide bundle plus the icons of Glint's
//! components, and the extra icons of the tool views) and the few Lucide icons only
//! the shell needs (maximize/restore, split, notifications, …).

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ShellIcons,
    [
        Minimize2,
        GitFork,
        CaseSensitive,
        BellDot,
        CircleDashed,
        CircleCheckBig,
        Activity,
        ScrollText,
        SquareSplitHorizontal,
        SquareSplitVertical,
        Unplug,
        LogOut,
        TextCursorInput,
        Grip,
        Tag,
        Cloud,
        GitBranchPlus,
        Film,
        Music,
        ZoomIn,
        ZoomOut,
        Image,
        Binary,
        Pause,
        RotateCw,
        Volume1,
        Volume2,
        VolumeX,
        Repeat,
        // Machines: this computer, and a sign-in on another one.
        Laptop,
        LogIn,
        // Machines…, in the menu that says where a chat works.
        SlidersHorizontal,
    ]
);

/// Shell icons + tool icons + UI icons. Pass it to the application
/// (`gpui_kit::application().with_assets(AppAssets)`) or to a headless context.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ShellIcons.load(path)? {
            return Ok(Some(bytes));
        }
        glint_tools::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = glint_tools::Assets.list(path)?;
        for extra in ShellIcons.list(path)? {
            if !all.contains(&extra) {
                all.push(extra);
            }
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use glint_ui::IconName;
    use glint_ui::logo::{LOGO_GEM, LOGO_WORDMARK};

    /// Adds every Rust file under `folder` to `code`.
    fn read(folder: &Path, code: &mut String) {
        for entry in std::fs::read_dir(folder).expect("a folder of the sources") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                read(&path, code);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                code.push_str(&std::fs::read_to_string(&path).expect("a source file"));
            }
        }
    }

    /// An icon that no bundle has is drawn as nothing at all, without a word of it.
    #[test]
    fn every_icon_the_code_names_is_bundled() {
        let mut code = String::new();
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for entry in std::fs::read_dir(crates).expect("the crates") {
            let sources = entry.expect("an entry").path().join("src");
            if sources.is_dir() {
                read(&sources, &mut code);
            }
        }
        let name = |rest: &str| {
            rest.chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect()
        };
        let named: std::collections::HashSet<String> =
            code.split("IconName::").skip(1).map(name).collect();
        let named = IconName::ALL
            .iter()
            .filter(|icon| named.contains(&format!("{icon:?}")));
        assert!(named.clone().count() > 100, "the sources were read");
        let blank: Vec<_> = named
            .filter(|icon| {
                let bytes = AppAssets.load(&icon.path()).ok().flatten();
                !bytes.is_some_and(|bytes| String::from_utf8_lossy(&bytes).contains("<svg"))
            })
            .collect();
        assert_eq!(blank, Vec::<&IconName>::new(), "add them to a bundle");
        // The logo is served as they are, and a path that nothing has gives nothing.
        let paths = [LOGO_WORDMARK, LOGO_GEM, "icons/nothing.svg"];
        let found = paths.map(|path| AppAssets.load(path).is_ok_and(|bytes| bytes.is_some()));
        assert_eq!(found, [true, true, false]);
    }
}
