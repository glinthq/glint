//! The syntax colors of the code a chat shows: blocks of code in replies, diffs, commands, scripts.
//!
//! Code is parsed as it is drawn, which costs little once its languages were used in this run of
//! Glint. The first use of one compiles its queries, up to a few hundred milliseconds for a large
//! grammar, and reading up through a past chat would stop at the first block of each language. So
//! code that needs a new language, its own or one inside it, is parsed in the background, and has
//! no colors until then.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use glint_agent::tools::DiffLine;
use glint_syntax::{LanguageId, ParseControl, ParseError, Rope, SyntaxTree};
use gpui_kit::base::text::CodeBlock;
use gpui_kit::{App, AppContext as _, Context, WeakEntity};

use super::{
    AgentView, CodeHighlighter, DiffSyntax, highlight_code, highlight_diff, highlight_lines,
};

/// How many diffs and commands keep their colors. Those that changed since (an edit still
/// arriving) are not kept forever.
const KEPT: usize = 256;

/// What a chat does about the languages that were not used yet.
#[derive(Default)]
pub(super) struct NewLanguages {
    /// The grammars that are being made ready in the background, by name. Each once: other code
    /// that needs the same one would only hold up more of the threads that texts are read on.
    loading: HashSet<&'static str>,
    /// The blocks of code in replies that the highlighter left without colors, and the grammar
    /// each needs. It only marks them, as it is given nothing of the app to ask with:
    /// [`want_block`] asks for them.
    bare: Bare,
}

type Bare = Arc<Mutex<HashMap<u64, &'static str>>>;

fn lock(bare: &Bare) -> MutexGuard<'_, HashMap<u64, &'static str>> {
    bare.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The language a code fence names, when Glint has a grammar for it.
pub(super) fn fenced(language: Option<&str>) -> Option<LanguageId> {
    language
        .and_then(LanguageId::from_name)
        .filter(|language| language.has_grammar())
}

/// What a block of code says, as [`NewLanguages`] keeps it.
fn block_key(language: Option<&str>, code: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    (language, code).hash(&mut hasher);
    hasher.finish()
}

/// Colors the blocks of code in replies, those whose languages are ready.
pub(super) fn block_highlighter(
    languages: &NewLanguages,
    theme: glint_theme::Theme,
) -> CodeHighlighter {
    let bare = languages.bare.clone();
    Arc::new(move |block: &CodeBlock| {
        let (language, code) = (block.lang(), block.code());
        let control = ParseControl::new().ready_only();
        let colors = highlight_code(language.as_deref(), &code, &theme, &control);
        if let Err(ParseError::NotReady(grammar)) = colors {
            lock(&bare).insert(block_key(language.as_deref(), &code), grammar);
        }
        colors.unwrap_or_default()
    })
}

/// Has the chat make ready the languages of a block of code, `language` as its fence names it, if
/// the highlighter left it without colors. For every block as it is drawn, after the highlighter.
pub(super) fn want_block(
    languages: &NewLanguages,
    chat: WeakEntity<AgentView>,
) -> impl Fn(Option<&str>, &str, &mut App) + Send + Sync + 'static {
    let bare = languages.bare.clone();
    move |language, code, cx| {
        if lock(&bare).is_empty() {
            return;
        }
        let grammar = lock(&bare).get(&block_key(language, code)).copied();
        let (Some(grammar), Some(language)) = (grammar, fenced(language)) else {
            return;
        };
        let (chat, code) = (chat.clone(), code.to_owned());
        cx.defer(move |cx| {
            chat.update(cx, |chat, cx| {
                let parse = move || SyntaxTree::parse(language, &Rope::from_str(&code)).is_ok();
                chat.make_ready(grammar, parse, cx);
            })
            .ok();
        });
    }
}

/// Code that is drawn by the line.
pub(super) enum Code {
    /// Code in the language of this id.
    Lines {
        code: String,
        language: &'static str,
    },
    /// The lines of a diff of the file at `path`.
    Diff { path: PathBuf, lines: Vec<DiffLine> },
}

impl Code {
    fn syntax(&self, control: &ParseControl) -> Result<DiffSyntax, ParseError> {
        match self {
            Self::Lines { code, language } => highlight_lines(code, language, control),
            Self::Diff { path, lines } => highlight_diff(path, lines, control),
        }
    }
}

impl AgentView {
    /// Makes `grammar` ready in the background, and has the chat drawn again with its colors.
    /// `parse` parses the code that needs it, with no limit: all else that code needs is ready
    /// then, too.
    fn make_ready(
        &mut self,
        grammar: &'static str,
        parse: impl FnOnce() -> bool + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.new_languages.loading.insert(grammar) {
            return;
        }
        let parse = cx.background_spawn(async move { parse() });
        cx.spawn(async move |this, cx| {
            parse.await;
            this.update(cx, |this, cx| {
                this.new_languages.loading.remove(grammar);
                // A block of code keeps its colors, or that it has none, as long as the
                // highlighter stays the same one. Another one marks anew what still waits.
                lock(&this.new_languages.bare).clear();
                this.code_highlighter = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The colors of the lines that `key` stands for: `code` is parsed the first time it is shown.
    /// None as long as it needs a language that is not ready.
    pub(super) fn kept_syntax(
        &mut self,
        key: u64,
        code: impl FnOnce() -> Code,
        cx: &mut Context<Self>,
    ) -> Rc<DiffSyntax> {
        if let Some(syntax) = self.diff_syntax.get(&key) {
            return syntax.clone();
        }
        let code = code();
        let syntax = code.syntax(&ParseControl::new().ready_only());
        if let Err(ParseError::NotReady(grammar)) = syntax {
            let parse = move || code.syntax(&ParseControl::new()).is_ok();
            self.make_ready(grammar, parse, cx);
            return Rc::default();
        }
        if self.diff_syntax.len() >= KEPT {
            self.diff_syntax.clear();
        }
        let syntax = Rc::new(syntax.unwrap_or_default());
        self.diff_syntax.insert(key, syntax.clone());
        syntax
    }
}

#[cfg(test)]
mod tests {
    use glint_tools::test_support::views;
    use gpui_kit::TestAppContext;

    use super::*;

    /// Drawing code in a language that was not used yet compiles nothing, also not for a language
    /// inside it: the code has no colors, and gets them once it was parsed in the background. So
    /// for a block of code in a reply, which keeps its colors until the highlighter is another
    /// one, and for a script.
    #[gpui_kit::test]
    fn a_new_language_is_made_ready_away_from_the_drawing(cx: &mut TestAppContext) {
        views::setup(cx);
        cx.update(crate::init);
        let (window, chat) = views::open(cx, |window, cx| {
            AgentView::new(None, "/nonexistent/claude", window, cx)
        });
        let page = |language, code| format!("# Title\n\n```{language}\n{code}\n```\n");
        SyntaxTree::parse(LanguageId::Markdown, &Rope::from_str("# Title\n")).expect("parse");
        let reply = page("swift", "let answer = 42");
        let block = CodeBlock::from_code(reply.clone(), Some("markdown"));
        let theme = cx.update(|cx| glint_theme::theme(cx).clone());
        let highlight = cx.update(|cx| {
            chat.update(cx, |chat, _| {
                let highlighter = block_highlighter(&chat.new_languages, theme.clone());
                chat.code_highlighter = Some((theme.syntax.keyword, highlighter.clone()));
                highlighter
            })
        });
        let script = |cx: &mut TestAppContext| {
            views::with_window(cx, window, &chat, |chat, _, cx| {
                let code = page("kotlin", "val answer = 42");
                let language = "markdown";
                chat.kept_syntax(7, || Code::Lines { code, language }, cx)
            })
        };

        assert!(highlight(&block).is_empty());
        cx.update(|cx| {
            let want = want_block(&chat.read(cx).new_languages, chat.downgrade());
            want(Some("markdown"), &reply, cx);
        });
        assert!(script(cx).is_empty());
        for language in [LanguageId::Swift, LanguageId::Kotlin] {
            assert!(!language.is_ready(), "{language:?} was compiled at once");
        }

        cx.run_until_parked();
        assert!(!highlight(&block).is_empty());
        let highlighter = cx.update(|cx| chat.read(cx).code_highlighter.clone());
        let same = highlighter.is_some_and(|(_, now)| Arc::ptr_eq(&now, &highlight));
        assert!(!same, "the blocks drawn before keep having no colors");
        assert!(!script(cx)[3].is_empty());
    }
}
