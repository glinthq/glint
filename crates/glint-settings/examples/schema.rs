//! Prints the JSON Schema of `settings.json`: `cargo run -p glint-settings --example schema`.

fn main() {
    match serde_json::to_string_pretty(glint_settings::settings::settings_schema()) {
        Ok(text) => println!("{text}"),
        Err(e) => eprintln!("cannot serialize schema: {e}"),
    }
}
