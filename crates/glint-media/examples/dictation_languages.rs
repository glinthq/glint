//! Lists the languages dictation offers on this Mac (the preferred languages
//! speech recognition knows). Asks for no permission.
//!
//! ```text
//! cargo run -p glint-media --example dictation_languages
//! ```

fn main() {
    for language in glint_media::dictation::languages() {
        println!("{}  {}  {}", language.short, language.id, language.name);
    }
}
