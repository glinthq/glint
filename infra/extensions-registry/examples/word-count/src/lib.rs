//! Word Count: a command that shows how many words the active document has, in a notification. An
//! example of an extension with code.

use glint_extension_api::{Extension, Level, host};

struct WordCount;

impl Extension for WordCount {
    fn run_command(id: String, _args: String) -> Result<(), String> {
        if id != "word-count.count" {
            return Err(format!("Word Count has no command {id}"));
        }
        let document = host::active_document().ok_or("No document is open.")?;
        let words = document.text.split_whitespace().count();
        let message = match words {
            1 => "1 word".to_string(),
            n => format!("{n} words"),
        };
        host::notify(Level::Info, &message, &[]);
        Ok(())
    }
}

glint_extension_api::register!(WordCount);
