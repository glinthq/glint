//! Words that name a part of the system, by their English, as `glint_platform::Platform`
//! gives them to menus. Each keeps its system: Finder, File Explorer («Проводник»), the
//! Recycle Bin («Корзина»). Command titles on each platform are in `commands.rs`.

/// `(English, Russian)`.
pub(crate) const WORDS: &[(&str, &str)] = &[
    ("Reveal in Finder", "Показать в Finder"),
    ("Reveal in File Explorer", "Показать в проводнике"),
    ("Open Containing Folder", "Открыть содержащую папку"),
    ("Move to Trash", "Переместить в корзину"),
    ("Move to Recycle Bin", "Переместить в корзину"),
    ("Quit Glint", "Завершить Glint"),
    ("Quit", "Завершить"),
    ("Exit", "Выход"),
];
