//! A test extension with a view: the first word of the file's text says what `draw` does, and the
//! rest is what it is about. It writes every drawing to its log, so a test can count them.

use std::hint::black_box;
use std::sync::OnceLock;
use std::time::Duration;

use glint_extension_api::{Extension, Level, Picture, ViewFile, host};

struct Views;

fn log(message: &str) {
    host::log(Level::Info, message);
}

fn spin() -> ! {
    let mut n: u64 = 0;
    loop {
        n = black_box(n.wrapping_add(1));
    }
}

/// A picture of 200 by 100 with `inside` in it.
fn svg(inside: &str) -> Result<Picture, String> {
    Ok(Picture {
        svg: format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="100">{inside}</svg>"#
        ),
    })
}

/// What the host said to code that runs as the component starts, before any call.
static AT_START: OnceLock<String> = OnceLock::new();

/// The linker's list of functions a component runs as it starts.
#[used]
#[unsafe(link_section = ".init_array")]
static START: extern "C" fn() = at_start;

extern "C" fn at_start() {
    AT_START.get_or_init(asks);
}

/// Asks the host for everything it does not give to a drawing.
fn asks() -> String {
    let said = [
        host::read_file("/", "a.txt").err(),
        host::download("server").err(),
        host::which("/", "probe-server"),
        host::active_document().map(|document| document.path),
        host::apply_edits("/a.txt", &[]).err(),
        host::notify(Level::Info, "hello", &[]).map(|button| button.to_string()),
        host::pick("Pick one", &[]).map(|item| item.to_string()),
        host::open("/a.txt", None).err(),
    ];
    said.map(|said| said.unwrap_or_else(|| "none".to_string()))
        .join("; ")
}

impl Extension for Views {
    fn run_command(id: String, _args: String) -> Result<(), String> {
        log(&format!("ran {id}"));
        Ok(())
    }

    fn draw(view: String, file: ViewFile) -> Result<Picture, String> {
        let ViewFile { name, text, dark } = file;
        let text = text.trim_end();
        let (what, about) = text.split_once(' ').unwrap_or((text, ""));
        log(&format!("draw {view} {name} dark {dark}: {text}"));
        match what {
            // A rectangle of the color `about`: what a test looks for in the picture.
            "fill" => svg(&format!(
                r#"<rect width="200" height="100" fill="{about}"/>"#
            )),
            // `about` as text, in the font family before its first colon.
            "text" => {
                let (family, words) = about.split_once(": ").unwrap_or(("", about));
                svg(&format!(
                    r#"<text x="10" y="60" font-size="40" font-family="{family}">{words}</text>"#
                ))
            }
            // A picture at the address `about`, over the whole of it.
            "image" => svg(&format!(
                r#"<image width="200" height="100" xlink:href="{about}"/>"#
            )),
            // `about` as it is: an SVG that is none, too.
            "raw" => Ok(Picture {
                svg: about.to_string(),
            }),
            "sleep" => {
                std::thread::sleep(Duration::from_millis(about.parse().unwrap_or(0)));
                log("slept");
                svg(r#"<rect width="200" height="100" fill="blue"/>"#)
            }
            "loop" => spin(),
            "alloc" => {
                let megabytes: usize = about.parse().unwrap_or(0);
                let block = vec![1u8; megabytes * 1024 * 1024];
                log(&format!("allocated {}", black_box(&block).len()));
                svg("")
            }
            // An SVG of `about` megabytes.
            "large" => svg(&" ".repeat(about.parse::<usize>().unwrap_or(0) * 1024 * 1024)),
            "asks" => Err(asks()),
            "asked-at-start" => Err(AT_START.get().cloned().unwrap_or_default()),
            "trap" => panic!("asked to"),
            _ => Err(format!("This is not a drawing: {text}")),
        }
    }
}

glint_extension_api::register!(Views);
