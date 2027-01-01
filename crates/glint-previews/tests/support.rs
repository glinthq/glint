//! What the tests share: a folder, a small store and the pictures it gives.

use std::path::{Path, PathBuf};
use std::process::Output;

use base64::Engine as _;
use glint_extensions::store::index::{self, Index};
use glint_extensions::store::publish;
use glint_extensions::store::stand_in::StoreStandIn;
use glint_platform::process::Spawn as _;
use image::RgbaImage;
use serde_json::{Value, json};

/// A folder of a test, removed at its end.
pub struct Dir(PathBuf);

impl Dir {
    pub fn new(name: &str) -> Self {
        let path = glint_platform::temp::run_dir(&format!("glint-previews-test-{name}"));
        std::fs::create_dir_all(&path).expect("a folder");
        Self(std::fs::canonicalize(path).expect("its path"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes the files of an extension into the folder `name` here.
    pub fn unpacked(&self, name: &str, files: &Files) -> PathBuf {
        let folder = self.0.join(name);
        for (path, bytes) in files {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
            std::fs::write(path, bytes).expect("a file");
        }
        folder
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("the folder is removed");
    }
}

/// An extension's files: path and bytes.
pub type Files = Vec<(String, Vec<u8>)>;

/// The manifest of an extension of the store.
pub fn manifest(id: &str, version: &str, contributes: Value) -> Value {
    json!({
        "id": id, "name": id, "version": version, "publisher": "glint", "description": "A pack.",
        "license": "MIT", "repository": "https://github.com/glinthq/extensions",
        "glint": ">=0.8.0", "contributes": contributes,
    })
}

/// `value` as a file at `path`.
pub fn file(path: &str, value: &Value) -> (String, Vec<u8>) {
    (path.into(), value.to_string().into_bytes())
}

/// A pack with one theme, which `theme` is, in `themes/theme.json`: as a dark and as a light one.
pub fn theme_pack(id: &str, version: &str, theme: &Value) -> Files {
    let contributes = json!({ "themes": [
        { "label": "Night", "uiTheme": "vs-dark", "path": "themes/theme.json" },
        { "label": "Day", "uiTheme": "vs", "path": "themes/theme.json" },
    ] });
    vec![
        file("glint-extension.json", &manifest(id, version, contributes)),
        file("themes/theme.json", theme),
    ]
}

/// A theme that says little: Glint fills in the rest.
pub fn night() -> Value {
    json!({
        "colors": { "editor.background": "#102030", "editor.foreground": "#ddeeff" },
        "tokenColors": [{ "scope": "keyword", "settings": { "foreground": "#ff000080" } }],
    })
}

/// A pack with one icon theme, which `theme` is, in `icons/theme.json`, and the icons `files`.
pub fn icon_pack(id: &str, theme: &Value, files: &[(&str, &[u8])]) -> Files {
    let contributes = json!({ "iconThemes": [
        { "id": id, "label": "Squares", "path": "icons/theme.json" }
    ] });
    let mut pack = vec![
        file("glint-extension.json", &manifest(id, "1.0.0", contributes)),
        file("icons/theme.json", theme),
    ];
    pack.extend(
        files
            .iter()
            .map(|(path, bytes)| (format!("icons/{path}"), bytes.to_vec())),
    );
    pack
}

/// An SVG that is one square of `color`.
pub fn square(color: &str) -> Vec<u8> {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="{color}"/></svg>"#
    )
    .into_bytes()
}

/// A store on this machine with its archives in a folder.
pub struct Store {
    pub dir: Dir,
    pub stand_in: StoreStandIn,
}

impl Store {
    pub fn new(name: &str) -> Self {
        let dir = Dir::new(name);
        std::fs::create_dir(dir.path().join("archives")).expect("a folder");
        Self {
            dir,
            stand_in: StoreStandIn::start().expect("a store"),
        }
    }

    pub fn publish(&self, files: &Files) {
        let mut sorted: Vec<(String, Vec<u8>, bool)> = files
            .iter()
            .map(|(path, bytes)| (path.clone(), bytes.clone(), false))
            .collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let manifest: Value = serde_json::from_slice(&files[0].1).expect("a manifest");
        let field = |key: &str| manifest[key].as_str().expect("a field").to_string();
        let archive = publish::archive_of(&sorted).expect("an archive");
        std::fs::write(self.archive(&field("id"), &field("version")), archive).expect("written");
        let files: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
            .collect();
        self.stand_in.publish(&files).expect("published");
    }

    /// The archive of a published pack.
    pub fn archive(&self, id: &str, version: &str) -> PathBuf {
        let name = publish::archive_name(id, version);
        self.dir.path().join("archives").join(name)
    }

    /// The store's index.
    pub fn index(&self) -> Index {
        index::verify(
            &self.stand_in.index_text(),
            &self.stand_in.key().public_key(),
        )
        .expect("the index")
    }

    /// Runs a command over the store's index, with its key unless `strange`.
    pub fn run(&self, command: &str, args: &[&str], strange: bool) -> Output {
        let index = self.dir.path().join("index.json");
        std::fs::write(&index, self.stand_in.index_text()).expect("written");
        let key = self.stand_in.key().public_key().to_string();
        let mut all = vec![command, "--index", index.to_str().expect("a path")];
        if !strange {
            all.extend(["--key", &key]);
        }
        all.extend(args);
        run(&all)
    }

    /// Runs `make`: how it ended, and the bytes of its file.
    pub fn make(&self) -> (Output, Vec<u8>) {
        let (archives, out) = (
            self.dir.path().join("archives"),
            self.dir.path().join("out.json"),
        );
        let args = [
            "--archives",
            archives.to_str().expect("a path"),
            "--out",
            out.to_str().expect("a path"),
        ];
        let output = self.run("make", &args, false);
        (output, std::fs::read(out).expect("the file"))
    }
}

/// Runs `glint-previews`.
pub fn run(args: &[&str]) -> Output {
    glint_platform::command(env!("CARGO_BIN_EXE_glint-previews"))
        .args(args)
        .output_alone()
        .expect("glint-previews runs")
}

/// What a run that has to end well wrote.
#[track_caller]
pub fn said(output: &Output) -> String {
    assert!(output.status.success(), "{}", complaint(output));
    String::from_utf8(output.stdout.clone()).expect("words")
}

/// What a run complained about.
pub fn complaint(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The picture `name` of the file or the entry `made`.
#[track_caller]
pub fn picture(made: &Value, name: &Value) -> RgbaImage {
    let text = made["pictures"][name.as_str().expect("a name")]
        .as_str()
        .expect("a picture");
    let png = base64::engine::general_purpose::STANDARD
        .decode(text)
        .expect("base64");
    png_of(&png)
}

#[track_caller]
pub fn png_of(bytes: &[u8]) -> RgbaImage {
    let picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .expect("a PNG")
        .into_rgba8();
    assert_eq!(picture.dimensions(), (1200, 40));
    picture
}

/// The sample `name` cut out of a picture.
#[track_caller]
pub fn sample(picture: &RgbaImage, name: &str) -> RgbaImage {
    let place = glint_previews::icons::names()
        .iter()
        .position(|known| known == name)
        .expect("a sample");
    let left = u32::try_from(place).expect("a small number") * 40;
    image::imageops::crop_imm(picture, left, 0, 40, 40).to_image()
}
