//! What a manifest says about code: `code`, `permissions`, `contributes.commands`,
//! `contributes.views`, `contributes.configuration` and a language server's `hooks`.
//!
//! All of them need `code`: without a component nothing answers a hook, runs a
//! command or reads a setting, so a manifest that has them and no `code` is a
//! mistake, said where it is.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use glint_extension_host::{Api, ExtensionInfo, Hook, LoadError, Permissions, ServerHooks};
use jsonc_parser::ast::{Object, ObjectProp, Value as Ast};
use serde_json::Value;

use super::{Fields, Manifest, ReadError, Reader, name_of, name_range, range_of, to_json};

/// An extension's component (`"code": { "wasm": "extension.wasm", "api": "0.2" }`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// The component, in the extension's folder (`/`-separated).
    pub wasm: String,
    /// The version of the extension API it was built for: `0.1`, `0.2`, `0.3`.
    pub api: String,
}

/// A command an extension brings, for ⇧⌘P and `keymap.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandContribution {
    /// Its id, the extension's and a dot first: `lua-tools.sortRequires`.
    pub id: String,
    /// Its title, in English.
    pub title: String,
    /// What stands before the title in ⇧⌘P ("Lua: Sort Requires"); the
    /// extension's name when it says none.
    pub category: Option<String>,
    /// Its title and category in Russian, if it has them.
    pub ru: Option<CommandNames>,
}

/// A command's names in another language (`l10n.ru`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandNames {
    /// The title.
    pub title: String,
    /// The category, if it is translated.
    pub category: Option<String>,
}

/// One capability requested by a panel. A new capability needs separate review.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelAccess {
    /// Live chat summaries and their questions.
    Chats,
    /// Work summaries and the tasks' links.
    Tasks,
    /// Offer the person's answers on Glint's own question controls.
    Reply,
    /// Keep the panel's own data across restarts.
    Storage,
    /// Ask for a notification, subject to Glint's notification settings.
    Notifications,
}

impl PanelAccess {
    /// The spelling used by the manifest and the permission record.
    pub fn name(self) -> &'static str {
        match self {
            Self::Chats => "chats",
            Self::Tasks => "tasks",
            Self::Reply => "reply",
            Self::Storage => "storage",
            Self::Notifications => "notifications",
        }
    }
}

/// A panel has an open command of its own, even without a status item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelContribution {
    /// The panel and its open command, prefixed by the extension's id.
    pub id: String,
    /// Title in English.
    pub title: String,
    /// Russian title, when supplied by the author.
    pub ru: Option<String>,
    /// The author also wants the panel reachable from the status bar.
    pub status_bar: bool,
    /// The only capabilities available in this panel.
    pub access: Vec<PanelAccess>,
}

/// A view an extension brings: files it shows as a picture (`contributes.views`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewContribution {
    /// Its id, the extension's and a dot first: `excalidraw.drawing`.
    pub id: String,
    /// What the file is in it, in English: "Drawing", as "Open as Drawing" says it.
    pub title: String,
    /// Its title in Russian, if it has one (`l10n.ru.title`).
    pub ru: Option<String>,
    /// The patterns of the names of its files, as written: `*.excalidraw`.
    pub files: Vec<String>,
    /// The fonts its pictures are drawn with (absolute), TTF or OTF files in its folder.
    pub fonts: Vec<PathBuf>,
}

/// A command the extension's view handles through `edit` while it has the keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewAction {
    /// Stable command id prefixed by the extension id.
    pub id: String,
    /// The action's English name in the palette.
    pub title: String,
    /// Its Russian name, if the extension supplied one.
    pub ru: Option<String>,
    /// A name from Glint's icons, never a path supplied by the extension.
    pub icon: Option<String>,
    /// Default shortcut in the spelling of `keymap.json`.
    pub key: Option<String>,
    /// Additional default shortcuts for the same command, in declaration order.
    pub alternate_keys: Vec<String>,
    /// The toolbar shows the action's icon while the view is open.
    pub toolbar: bool,
    /// The heading for this choice in the toolbar's popover.
    pub group: Option<String>,
    /// The Russian heading, if supplied by the extension.
    pub group_ru: Option<String>,
    /// A color choice as `#rrggbb` or `transparent`.
    pub swatch: Option<String>,
}

impl ViewContribution {
    /// Whether a file called `name` (without its folder) is one of its files.
    pub fn fits(&self, name: &str) -> bool {
        self.files.iter().any(|pattern| name_fits(pattern, name))
    }
}

/// Whether the file name `name` fits `pattern`: `*` is any run of characters, `?` is one, and
/// capitals do not matter, as in VS Code's `customEditors`.
pub fn name_fits(pattern: &str, name: &str) -> bool {
    let chars = |text: &str| text.to_lowercase().chars().collect::<Vec<char>>();
    let (pattern, name) = (chars(pattern), chars(name));
    // The patterns' prefixes that fit the name read so far.
    let mut fits = vec![false; pattern.len() + 1];
    fits[0] = true;
    let stars = |fits: &mut Vec<bool>| {
        for (at, c) in pattern.iter().enumerate() {
            fits[at + 1] |= *c == '*' && fits[at];
        }
    };
    stars(&mut fits);
    for read in name {
        let mut next = vec![false; pattern.len() + 1];
        for (at, c) in pattern.iter().enumerate() {
            match c {
                '*' => next[at + 1] |= fits[at + 1],
                c => next[at + 1] |= fits[at] && (*c == '?' || *c == read),
            }
        }
        stars(&mut next);
        fits = next;
    }
    fits[pattern.len()]
}

/// A settings key an extension brings (`contributes.configuration`).
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigurationKey {
    /// The key, the extension's id and a dot first: `lua-tools.style`.
    pub key: String,
    /// What it takes: `type`, `default` and `description`, and those of `enum`,
    /// `minimum`, `maximum` and `items` it has. The default fits it.
    pub schema: Value,
}

// A schema holds no NaN: JSON has none.
impl Eq for ConfigurationKey {}

/// The kinds of value a key of `configuration` takes.
const TYPES: &[&str] = &["string", "number", "integer", "boolean", "array"];

impl Manifest {
    pub(super) fn has_view_action(&self, id: &str) -> bool {
        self.editable_views.values().flatten().any(|a| a.id == id)
    }

    /// What the extension host is told about this extension, in `dir`; `None` for
    /// one without code.
    pub fn code_info(&self, dir: &Path) -> Option<ExtensionInfo> {
        let code = self.code.as_ref()?;
        Some(ExtensionInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            dir: dir.to_path_buf(),
            wasm: code.wasm.split('/').collect::<PathBuf>(),
            api: code.api.clone(),
            permissions: self.permissions.clone(),
            downloads: self.downloads.iter().map(|d| d.name.clone()).collect(),
            servers: self
                .language_servers
                .iter()
                .filter(|server| !server.hooks.is_empty())
                .map(|server| ServerHooks {
                    id: server.id.clone(),
                    name: server.name.clone(),
                    hooks: server.hooks.clone(),
                })
                .collect(),
            commands: self.commands.iter().map(|c| c.id.clone()).collect(),
            views: self.views.iter().map(|view| view.id.clone()).collect(),
            editable_views: self.editable_views.keys().cloned().collect(),
            panels: self.panels.iter().map(|panel| panel.id.clone()).collect(),
        })
    }
}

const VIEW_ICONS: &[&str] = &[
    "pencil",
    "trash",
    "copy",
    "square",
    "circle",
    "arrow-right",
    "rotate-cw",
    "rotate-ccw",
    "file-text",
    "square-pen",
    "plus",
    "minus",
    "mouse-pointer-2",
    "diamond",
    "move-up-right",
    "type",
    "eraser",
    "palette",
    "hand",
    "lock",
    "frame",
    "sticky-note",
    "paint-bucket",
];

impl<'a> Reader<'a> {
    pub(super) fn code(&self, prop: &ObjectProp<'a>) -> Result<Code, ReadError> {
        let object = self.object(&prop.value, "`code`")?;
        let fields = self.fields(object, &["wasm", "api"])?;
        let api_prop = self.required(&fields, "api", object)?;
        let api = self.text(api_prop)?;
        match Api::parse(&api) {
            Ok(_) => {}
            Err(LoadError::NeedsNewerGlint { .. }) => return Err(ReadError::NeedsNewerGlint),
            Err(_) => {
                return Err(self.error(
                    range_of(&api_prop.value),
                    format!(
                        "`{api}` is not a version of the extension API: {}",
                        Api::ALL.map(Api::name).join(", ")
                    ),
                ));
            }
        }
        let wasm_prop = self.required(&fields, "wasm", object)?;
        let wasm = self.inner_path(wasm_prop)?;
        if !wasm.ends_with(".wasm") {
            return Err(self.error(range_of(&wasm_prop.value), "`wasm` is a .wasm file"));
        }
        Ok(Code { wasm, api })
    }

    pub(super) fn permissions(&self, prop: &ObjectProp<'a>) -> Result<Permissions, ReadError> {
        let object = self.object(&prop.value, "`permissions`")?;
        let fields = self.fields(object, &["programs", "files"])?;
        let mut permissions = Permissions::default();
        if let Some(prop) = fields.get("programs") {
            for item in self.list(prop)? {
                let name = self.string_value(item, "each of `programs`")?;
                if !is_program_name(&name) {
                    return Err(self.error(
                        range_of(item),
                        format!("`{name}` is not a program's name: no path, no spaces"),
                    ));
                }
                if permissions.programs.contains(&name) {
                    return Err(self.error(range_of(item), format!("`{name}` is written twice")));
                }
                permissions.programs.push(name);
            }
        }
        if let Some(prop) = fields.get("files") {
            for item in self.list(prop)? {
                let what = self.string_value(item, "each of `files`")?;
                if what != "project" {
                    return Err(self.error(
                        range_of(item),
                        format!("`{what}` is not what an extension may read: only \"project\""),
                    ));
                }
                permissions.project_files = true;
            }
        }
        Ok(permissions)
    }

    /// Refuses the field `prop`, which only an extension with code has a use for,
    /// when there is no code.
    pub(super) fn needs_code(
        &self,
        code: Option<&Code>,
        prop: &ObjectProp<'a>,
    ) -> Result<(), ReadError> {
        if code.is_some() {
            return Ok(());
        }
        Err(self.error(
            name_range(prop),
            format!(
                "`{}` is for an extension with `code`, which this one has none of",
                name_of(prop)
            ),
        ))
    }

    /// One line of text that is not empty.
    fn line(&self, prop: &ObjectProp<'a>) -> Result<String, ReadError> {
        let text = self.text(prop)?;
        if text.contains(['\n', '\r']) {
            return Err(self.error(
                range_of(&prop.value),
                format!("`{}` is one line", name_of(prop)),
            ));
        }
        Ok(text)
    }

    pub(super) fn command(
        &self,
        value: &Ast<'a>,
        extension: &str,
    ) -> Result<CommandContribution, ReadError> {
        let object = self.object(value, "a command")?;
        let fields = self.fields(object, &["id", "title", "category", "l10n"])?;
        let id_prop = self.required(&fields, "id", object)?;
        let id = self.string(id_prop)?;
        if !is_name_of(&id, extension) {
            return Err(self.error(
                range_of(&id_prop.value),
                format!(
                    "`{id}` is not a command of this extension: `{extension}.` and a name of \
                     letters, digits, dots, dashes and underscores"
                ),
            ));
        }
        let title = self.line(self.required(&fields, "title", object)?)?;
        let category = self.optional_line(&fields, "category")?;
        let ru = match fields.get("l10n") {
            None => None,
            Some(prop) => {
                let object = self.object(&prop.value, "`l10n`")?;
                match self.fields(object, &["ru"])?.get("ru") {
                    None => None,
                    Some(prop) => {
                        let object = self.object(&prop.value, "`ru`")?;
                        let fields = self.fields(object, &["title", "category"])?;
                        Some(CommandNames {
                            title: self.line(self.required(&fields, "title", object)?)?,
                            category: self.optional_line(&fields, "category")?,
                        })
                    }
                }
            }
        };
        Ok(CommandContribution {
            id,
            title,
            category,
            ru,
        })
    }

    pub(super) fn panel(
        &self,
        value: &Ast<'a>,
        extension: &str,
    ) -> Result<PanelContribution, ReadError> {
        let object = self.object(value, "a panel")?;
        let fields = self.fields(object, &["id", "title", "l10n", "statusBar", "access"])?;
        let id_prop = self.required(&fields, "id", object)?;
        let id = self.string(id_prop)?;
        if !is_panel_id(&id, extension) {
            return Err(self.error(
                range_of(&id_prop.value),
                format!("a panel id must start with `{extension}.` and fit in 128 bytes"),
            ));
        }
        let title = self.line(self.required(&fields, "title", object)?)?;
        let ru = match fields.get("l10n") {
            Some(prop) => {
                let locales = self.object(&prop.value, "`l10n`")?;
                let locales = self.fields(locales, &["ru"])?;
                if let Some(ru) = locales.get("ru") {
                    let names = self.object(&ru.value, "`ru`")?;
                    Some(self.line(self.required(
                        &self.fields(names, &["title"])?,
                        "title",
                        names,
                    )?)?)
                } else {
                    None
                }
            }
            None => None,
        };
        if [&title]
            .into_iter()
            .chain(&ru)
            .any(|s| s.len() > 160 || s.chars().any(char::is_control))
        {
            return Err(self.error(
                range_of(value),
                "a panel title must fit in 160 bytes without control characters",
            ));
        }
        let status_bar = match fields.get("statusBar").map(|p| &p.value) {
            Some(Ast::BooleanLit(lit)) => lit.value,
            Some(other) => {
                return Err(self.error(range_of(other), "`statusBar` must be true or false"));
            }
            None => false,
        };
        let mut access = Vec::new();
        if let Some(prop) = fields.get("access") {
            for asked in self.list(prop)? {
                let key = self.string_value(asked, "each panel permission")?;
                let right = match key.as_str() {
                    "chats" => PanelAccess::Chats,
                    "tasks" => PanelAccess::Tasks,
                    "reply" => PanelAccess::Reply,
                    "storage" => PanelAccess::Storage,
                    "notifications" => PanelAccess::Notifications,
                    _ => {
                        return Err(
                            self.error(range_of(asked), format!("unknown panel access `{key}`"))
                        );
                    }
                };
                if access.contains(&right) {
                    return Err(self.error(range_of(asked), format!("`{key}` is written twice")));
                }
                access.push(right);
            }
            if access.contains(&PanelAccess::Reply) && !access.contains(&PanelAccess::Chats) {
                return Err(self.error(range_of(&prop.value), "`reply` requires `chats`"));
            }
        }
        Ok(PanelContribution {
            id,
            title,
            ru,
            status_bar,
            access,
        })
    }

    pub(super) fn view(
        &self,
        value: &Ast<'a>,
        manifest: &Manifest,
    ) -> Result<(ViewContribution, Option<Vec<ViewAction>>), ReadError> {
        let extension = &manifest.id;
        let object = self.object(value, "a view")?;
        let fields = self.fields(
            object,
            &["id", "title", "files", "fonts", "l10n", "edits", "actions"],
        )?;
        let id_prop = self.required(&fields, "id", object)?;
        let id = self.string(id_prop)?;
        if !is_name_of(&id, extension) {
            return Err(self.error(
                range_of(&id_prop.value),
                format!(
                    "`{id}` is not a view of this extension: `{extension}.` and a name of \
                     letters, digits, dots, dashes and underscores"
                ),
            ));
        }
        let title = self.line(self.required(&fields, "title", object)?)?;
        let (ru, _) = self.view_text_ru(&fields, false)?;
        let files_prop = self.required(&fields, "files", object)?;
        let mut files: Vec<String> = Vec::new();
        for item in self.list(files_prop)? {
            let pattern = self.string_value(item, "each of `files`")?;
            if let Err(why) = pattern_of_names(&pattern) {
                return Err(self.error(range_of(item), format!("`{pattern}` {why}")));
            }
            if files.contains(&pattern) {
                return Err(self.error(range_of(item), format!("`{pattern}` is written twice")));
            }
            files.push(pattern);
        }
        if files.is_empty() {
            return Err(self.error(range_of(&files_prop.value), "`files` is empty"));
        }
        let mut fonts = Vec::new();
        if let Some(prop) = fields.get("fonts") {
            for item in self.list(prop)? {
                let path = self.string_value(item, "each of `fonts`")?;
                let Some(inner) = super::inside(&path) else {
                    return Err(self.error(
                        range_of(item),
                        format!("`{path}` leaves the extension's folder"),
                    ));
                };
                let lower = inner.to_ascii_lowercase();
                if !(lower.ends_with(".ttf") || lower.ends_with(".otf")) {
                    return Err(
                        self.error(range_of(item), format!("`{path}` is not a TTF or OTF file"))
                    );
                }
                fonts.push(self.file(&inner));
            }
        }
        let actions = self.view_actions(&fields, &id, manifest)?;
        Ok((
            ViewContribution {
                id,
                title,
                ru,
                files,
                fonts,
            },
            actions,
        ))
    }

    fn view_text_ru(
        &self,
        fields: &Fields<'_, 'a>,
        action: bool,
    ) -> Result<(Option<String>, Option<String>), ReadError> {
        let Some(prop) = fields.get("l10n") else {
            return Ok((None, None));
        };
        let object = self.object(&prop.value, "`l10n`")?;
        let locales = self.fields(object, &["ru"])?;
        let Some(prop) = locales.get("ru") else {
            return Ok((None, None));
        };
        let object = self.object(&prop.value, "`ru`")?;
        let names = self.fields(
            object,
            if action {
                &["title", "group"]
            } else {
                &["title"]
            },
        )?;
        let title = self.line(self.required(&names, "title", object)?)?;
        if let Some(prop) = names.get("group")
            && !fields.contains_key("group")
        {
            return Err(self.error(name_range(prop), "`l10n.ru.group` requires a group"));
        }
        Ok((Some(title), self.optional_line(&names, "group")?))
    }

    fn view_swatch(&self, fields: &Fields<'_, 'a>) -> Result<Option<String>, ReadError> {
        let Some(prop) = fields.get("swatch") else {
            return Ok(None);
        };
        if !fields.contains_key("group") {
            return Err(self.error(name_range(prop), "`swatch` requires a group"));
        }
        let color = self.text(prop)?;
        if color != "transparent"
            && !color
                .strip_prefix('#')
                .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(self.error(
                range_of(&prop.value),
                "`swatch` must be #rrggbb or transparent",
            ));
        }
        Ok(Some(color))
    }

    fn view_actions(
        &self,
        fields: &Fields<'_, 'a>,
        view: &str,
        manifest: &Manifest,
    ) -> Result<Option<Vec<ViewAction>>, ReadError> {
        let mut edits = false;
        if let Some(prop) = fields.get("edits") {
            if !manifest
                .code
                .as_ref()
                .is_some_and(|c| Api::parse(&c.api) == Ok(Api::V0_3))
            {
                return Err(self.error(name_range(prop), "`edits` requires extension API 0.3"));
            }
            let Ast::BooleanLit(value) = &prop.value else {
                return Err(self.error(range_of(&prop.value), "`edits` must be true or false"));
            };
            edits = value.value;
        }
        let Some(prop) = fields.get("actions") else {
            return Ok(edits.then(Vec::new));
        };
        if !edits {
            return Err(self.error(name_range(prop), "`actions` requires `edits` set to true"));
        }

        // All shortcuts in this view share a single namespace, including
        // aliases of a command and alternate spellings of its modifiers.
        let mut shortcuts = BTreeSet::new();
        let mut shortcut = |value: &Ast<'a>, key: String| {
            let Some(binding) = view_shortcut(&key) else {
                return Err(self.error(range_of(value), format!("`{key}` is not a view shortcut")));
            };
            if !shortcuts.insert(binding.clone()) {
                return Err(self.error(range_of(value), format!("`{key}` is written twice")));
            }
            Ok(binding)
        };
        let mut actions: Vec<ViewAction> = Vec::new();
        for item in self.list(prop)? {
            let object = self.object(item, "a view action")?;
            let fields = self.fields(
                object,
                &[
                    "id",
                    "title",
                    "l10n",
                    "icon",
                    "key",
                    "alternateKeys",
                    "toolbar",
                    "group",
                    "swatch",
                ],
            )?;
            let id_prop = self.required(&fields, "id", object)?;
            let id = self.string(id_prop)?;
            if id.len() > 128 || !is_name_of(&id, &manifest.id) {
                return Err(self.error(
                    range_of(&id_prop.value),
                    format!(
                        "a view action id must start with `{}.` and fit in 128 bytes",
                        manifest.id
                    ),
                ));
            }
            if id == view
                || manifest.commands.iter().any(|command| command.id == id)
                || manifest.views.iter().any(|known| known.id == id)
                || manifest.has_view_action(&id)
                || actions.iter().any(|action| action.id == id)
            {
                return Err(
                    self.error(range_of(&id_prop.value), format!("`{id}` is written twice"))
                );
            }
            let icon = if let Some(prop) = fields.get("icon") {
                let icon = self.text(prop)?;
                if !VIEW_ICONS.contains(&icon.as_str()) {
                    return Err(self.error(
                        range_of(&prop.value),
                        format!("unknown view action icon `{icon}`"),
                    ));
                }
                Some(icon)
            } else {
                None
            };
            let toolbar = match fields.get("toolbar") {
                Some(prop) => {
                    let Ast::BooleanLit(value) = &prop.value else {
                        return Err(
                            self.error(range_of(&prop.value), "`toolbar` must be true or false")
                        );
                    };
                    if value.value && icon.is_none() {
                        return Err(self.error(name_range(prop), "`toolbar` requires an icon"));
                    }
                    value.value
                }
                None => false,
            };
            if toolbar && let Some(group) = fields.get("group") {
                return Err(self.error(
                    name_range(group),
                    "a toolbar action cannot also be in a group",
                ));
            }
            let key = fields
                .get("key")
                .map(|prop| shortcut(&prop.value, self.text(prop)?))
                .transpose()?;
            let mut alternate_keys = Vec::new();
            if let Some(prop) = fields.get("alternateKeys") {
                for item in self.list(prop)? {
                    alternate_keys.push(shortcut(
                        item,
                        self.string_value(item, "each of `alternateKeys`")?,
                    )?);
                }
            }
            let (ru, group_ru) = self.view_text_ru(&fields, true)?;
            actions.push(ViewAction {
                id,
                title: self.line(self.required(&fields, "title", object)?)?,
                ru,
                icon,
                key,
                alternate_keys,
                toolbar,
                group: self.optional_line(&fields, "group")?,
                group_ru,
                swatch: self.view_swatch(&fields)?,
            });
        }
        Ok(Some(actions))
    }

    /// Refuses `views`, the field `prop`, in an extension whose code cannot draw.
    pub(super) fn needs_drawing(
        &self,
        code: Option<&Code>,
        prop: &ObjectProp<'a>,
    ) -> Result<(), ReadError> {
        self.needs_code(code, prop)?;
        if code.is_some_and(|code| Api::parse(&code.api) == Ok(Api::V0_1)) {
            return Err(self.error(
                name_range(prop),
                "`views` need code built for extension API 0.2 (`code.api`)",
            ));
        }
        Ok(())
    }

    fn optional_line(
        &self,
        fields: &Fields<'_, 'a>,
        name: &str,
    ) -> Result<Option<String>, ReadError> {
        fields.get(name).map(|prop| self.line(prop)).transpose()
    }

    pub(super) fn configuration(
        &self,
        prop: &ObjectProp<'a>,
        extension: &str,
    ) -> Result<Vec<ConfigurationKey>, ReadError> {
        let object = self.object(&prop.value, "`configuration`")?;
        let mut keys: Vec<ConfigurationKey> = Vec::new();
        for prop in &object.properties {
            let key = name_of(prop).to_string();
            if !is_name_of(&key, extension) {
                return Err(self.error(
                    name_range(prop),
                    format!(
                        "`{key}` is not a key of this extension: `{extension}.` and a name of \
                         letters, digits, dots, dashes and underscores"
                    ),
                ));
            }
            if keys.iter().any(|known| known.key == key) {
                return Err(self.error(name_range(prop), format!("`{key}` is written twice")));
            }
            let object = self.object(&prop.value, "a setting")?;
            let fields = self.schema_fields(object, true)?;
            self.text(self.required(&fields, "description", object)?)?;
            let schema = to_json(&prop.value);
            let default = self.required(&fields, "default", object)?;
            if let Err(why) = fits(&schema, &to_json(&default.value)) {
                return Err(self.error(range_of(&default.value), format!("`default` {why}")));
            }
            keys.push(ConfigurationKey { key, schema });
        }
        Ok(keys)
    }

    /// The fields of a setting's schema (or, not at the `top`, of an array's
    /// `items`), each of them of its shape.
    fn schema_fields<'r>(
        &self,
        object: &'r Object<'a>,
        top: bool,
    ) -> Result<Fields<'r, 'a>, ReadError> {
        let known: &[&str] = if top {
            &[
                "type",
                "enum",
                "default",
                "description",
                "minimum",
                "maximum",
                "items",
            ]
        } else {
            &["type", "enum", "minimum", "maximum"]
        };
        let fields = self.fields(object, known)?;
        let type_prop = self.required(&fields, "type", object)?;
        let kind = self.string(type_prop)?;
        if !TYPES.contains(&kind.as_str()) || (!top && kind == "array") {
            let taken = if top { TYPES } else { &TYPES[..4] };
            return Err(self.error(
                range_of(&type_prop.value),
                format!("`{kind}` is not one of {}", taken.join(", ")),
            ));
        }
        if let Some(prop) = fields.get("enum") {
            let items = self.list(prop)?;
            if items.is_empty() {
                return Err(self.error(range_of(&prop.value), "`enum` is empty"));
            }
            let plain = serde_json::json!({ "type": kind });
            for item in items {
                if let Err(why) = fits(&plain, &to_json(item)) {
                    return Err(self.error(range_of(item), format!("a value of `enum` {why}")));
                }
            }
        }
        for bound in ["minimum", "maximum"] {
            if let Some(prop) = fields.get(bound)
                && !(matches!(prop.value, Ast::NumberLit(_))
                    && ["number", "integer"].contains(&kind.as_str()))
            {
                return Err(self.error(
                    range_of(&prop.value),
                    format!("`{bound}` is a number, for a number or an integer"),
                ));
            }
        }
        match fields.get("items") {
            Some(prop) if kind == "array" => {
                self.schema_fields(self.object(&prop.value, "`items`")?, false)?;
            }
            Some(prop) => {
                return Err(self.error(name_range(prop), "`items` is for an array"));
            }
            None if kind == "array" => {
                return Err(self.error(object.range, "an array says what its `items` are"));
            }
            None => {}
        }
        Ok(fields)
    }

    /// A server's `hooks`, each once.
    pub(super) fn hooks(&self, prop: &ObjectProp<'a>) -> Result<Vec<Hook>, ReadError> {
        const ALL: [Hook; 3] = [
            Hook::Command,
            Hook::InitializationOptions,
            Hook::WorkspaceConfiguration,
        ];
        let mut hooks = Vec::new();
        for item in self.list(prop)? {
            let name = self.string_value(item, "each of `hooks`")?;
            let Some(hook) = ALL.into_iter().find(|hook| hook.name() == name) else {
                return Err(self.error(
                    range_of(item),
                    format!("`{name}` is not one of {}", ALL.map(Hook::name).join(", ")),
                ));
            };
            if hooks.contains(&hook) {
                return Err(self.error(range_of(item), format!("`{name}` is written twice")));
            }
            hooks.push(hook);
        }
        Ok(hooks)
    }
}

/// Whether `name` can only be a program's name, never a path or a command line.
fn is_program_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['.', '-'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
}

/// Whether `pattern` is one of a file's name that does not take every file; else what is wrong,
/// after the pattern.
fn pattern_of_names(pattern: &str) -> Result<(), &'static str> {
    if pattern.contains(['/', '\\']) {
        return Err("is a path: a view's files are found by their names");
    }
    if pattern.contains(['{', '}', '[', ']']) {
        return Err("is not a pattern of names: only `*` and `?` stand for characters");
    }
    if !pattern.chars().any(char::is_alphanumeric) {
        return Err("would take every file: name an ending, as `*.excalidraw`");
    }
    Ok(())
}

/// A view can claim a single keystroke. Chords stay with the person's keymap.
fn view_shortcut(key: &str) -> Option<String> {
    const NAMED_KEYS: &[&str] = &[
        "left",
        "right",
        "up",
        "down",
        "enter",
        "backspace",
        "escape",
        "delete",
        "tab",
        "home",
        "end",
        "pageup",
        "pagedown",
        "[",
        "]",
        ",",
        ".",
    ];
    const MODIFIERS: [&str; 4] = ["ctrl", "shift", "alt", "cmd"];
    let mut parts = key.rsplit('+');
    let key = parts.next()?;
    let function_key = key
        .strip_prefix('f')
        .is_some_and(|n| !n.starts_with('0') && matches!(n.parse::<u8>(), Ok(1..=24)));
    if !matches!(key.as_bytes(), [b'a'..=b'z' | b'0'..=b'9'])
        && !NAMED_KEYS.contains(&key)
        && !function_key
    {
        return None;
    }
    // One spelling for the same shortcut, whichever modifier came first.
    let mut modifiers = Vec::new();
    for modifier in parts {
        if !MODIFIERS.contains(&modifier) || modifiers.contains(&modifier) {
            return None;
        }
        modifiers.push(modifier);
    }
    let mut shortcut = String::new();
    for modifier in MODIFIERS {
        if modifiers.contains(&modifier) {
            shortcut.push_str(modifier);
            shortcut.push('+');
        }
    }
    shortcut.push_str(key);
    Some(shortcut)
}

/// Whether `name` is `extension`, a dot and a name of its own.
fn is_name_of(name: &str, extension: &str) -> bool {
    name.strip_prefix(extension)
        .and_then(|rest| rest.strip_prefix('.'))
        .is_some_and(|rest| {
            !rest.starts_with('.')
                && !rest.ends_with('.')
                && !rest.is_empty()
                && rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        })
}

/// The identifier accepted by both the manifest and the panel's state store.
pub fn is_panel_id(name: &str, extension: &str) -> bool {
    name.len() <= 128 && super::is_id(extension) && is_name_of(name, extension)
}

/// Why a value is not one its schema takes; the text follows the value's name.
#[derive(Debug, PartialEq, thiserror::Error)]
enum Misfit {
    #[error("is not of the type {0}")]
    Kind(String),
    #[error("is not one of its `enum`")]
    NotListed,
    #[error("is below its minimum, {0}")]
    Below(f64),
    #[error("is above its maximum, {0}")]
    Above(f64),
    #[error("has an item that {0}")]
    Item(#[source] Box<Misfit>),
}

/// Whether `value` is one `schema` takes.
fn fits(schema: &Value, value: &Value) -> Result<(), Misfit> {
    let kind = schema
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let right = match kind {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "array" => value.is_array(),
        _ => false,
    };
    if !right {
        return Err(Misfit::Kind(kind.to_string()));
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return Err(Misfit::NotListed);
    }
    if let Some(number) = value.as_f64() {
        let bound = |name: &str| schema.get(name).and_then(Value::as_f64);
        if let Some(minimum) = bound("minimum")
            && number < minimum
        {
            return Err(Misfit::Below(minimum));
        }
        if let Some(maximum) = bound("maximum")
            && number > maximum
        {
            return Err(Misfit::Above(maximum));
        }
    }
    if let (Some(items), Some(schema)) = (value.as_array(), schema.get("items")) {
        for item in items {
            fits(schema, item).map_err(|why| Misfit::Item(Box::new(why)))?;
        }
    }
    Ok(())
}
