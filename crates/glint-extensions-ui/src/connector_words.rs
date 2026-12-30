//! What a connector says before and after it is installed: its row's third line and the Signing in
//! text. Worded once, so the row, the page and the notification say the same.

use glint_extensions::glint::manifest::{
    Manifest, McpProgram, McpRun, McpServerContribution, McpSignInSpec,
};
use glint_l10n::{Locale, tr};

/// How a connector works, for its row's third line: "Remote · OAuth or an API key",
/// "Remote · a token", "Local · needs Node.js".
pub fn how_it_works(manifest: &Manifest, locale: Locale) -> Option<String> {
    Some(how_server_works(manifest.mcp_servers.first()?, locale))
}

/// [`how_it_works`] for one server.
pub fn how_server_works(server: &McpServerContribution, locale: Locale) -> String {
    match &server.run {
        McpRun::Remote { .. } => {
            let sign_in = match &server.sign_in {
                Some(McpSignInSpec {
                    oauth: true,
                    token: Some(token),
                }) => tr!(
                    locale,
                    "OAuth or {what}",
                    what = token_kind(&token.label, locale)
                ),
                Some(McpSignInSpec {
                    oauth: true,
                    token: None,
                }) => tr!(locale, "OAuth").to_owned(),
                Some(McpSignInSpec {
                    oauth: false,
                    token: Some(_),
                }) => tr!(locale, "a token").to_owned(),
                _ => tr!(locale, "no sign-in").to_owned(),
            };
            format!("{} · {sign_in}", tr!(locale, "Remote"))
        }
        McpRun::Local { program, .. } => {
            let needs = match program {
                McpProgram::Npx(_) => tr!(locale, "needs Node.js").to_owned(),
                McpProgram::Uvx(_) => tr!(locale, "needs uv").to_owned(),
                McpProgram::Download(_) => tr!(locale, "downloaded").to_owned(),
            };
            format!("{} · {needs}", tr!(locale, "Local"))
        }
    }
}

/// "an API key" for a label that says it is a key, "a token" otherwise.
fn token_kind(label: &str, locale: Locale) -> String {
    if label.to_lowercase().contains("key") {
        tr!(locale, "an API key").to_owned()
    } else {
        tr!(locale, "a token").to_owned()
    }
}

/// A connector's tools, as its manifest lists them: "Tools: list_issues, create_issue".
pub fn tools_line(server: &McpServerContribution, locale: Locale) -> Option<String> {
    (!server.tools.is_empty()).then(|| {
        let names: Vec<&str> = server.tools.iter().map(|tool| tool.name.as_str()).collect();
        tr!(locale, "Tools: {names}", names = names.join(", "))
    })
}

/// An installed connector's Signing in, on its page: who signs in, and what the others
/// need. `None` for one without a sign-in.
pub fn signing_in_line(
    server: &McpServerContribution,
    product: &str,
    locale: Locale,
) -> Option<String> {
    let text = match next_step(server, product, locale) {
        NextStep::OauthOrToken(text) | NextStep::OauthOnly(text) => text,
        NextStep::Token => {
            let label = server
                .sign_in
                .as_ref()
                .and_then(|sign_in| sign_in.token.as_ref())
                .map(|token| token.label.clone())
                .unwrap_or_default();
            tr!(
                locale,
                "It signs in with a {token}: Use a Token… in MCP Servers.",
                token = label
            )
        }
        NextStep::Nothing => return None,
    };
    Some(tr!(locale, "Signing in: {text}", text = text))
}

/// What comes after a connector is installed, for the notification and the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextStep {
    /// The agents sign in themselves; others use a token: the text, with Use a Token….
    OauthOrToken(String),
    /// Only the agents that sign in by OAuth can use it: the text.
    OauthOnly(String),
    /// A token only: the token dialog opens.
    Token,
    /// Nothing to do.
    Nothing,
}

/// What comes after `server` (named `product` for people) is installed.
pub fn next_step(server: &McpServerContribution, product: &str, locale: Locale) -> NextStep {
    match &server.sign_in {
        Some(McpSignInSpec {
            oauth: true,
            token: Some(_),
        }) => NextStep::OauthOrToken(tr!(
            locale,
            "Sign in to {name} once, and every agent uses it: Claude Code, Codex, Cursor and every profile. A token works too.",
            name = product
        )),
        Some(McpSignInSpec {
            oauth: true,
            token: None,
        }) => NextStep::OauthOnly(tr!(
            locale,
            "Sign in to {name} once, and every agent uses it: Claude Code, Codex, Cursor and every profile.",
            name = product
        )),
        Some(McpSignInSpec {
            oauth: false,
            token: Some(_),
        }) => NextStep::Token,
        _ => NextStep::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_extensions::glint::manifest::{McpToken, McpTool};

    /// A server without a sign-in, as `run` reaches it.
    fn server(run: McpRun) -> McpServerContribution {
        McpServerContribution {
            name: "acme".into(),
            run,
            sign_in: None,
            settings: Vec::new(),
            tools: Vec::new(),
        }
    }

    fn remote() -> McpServerContribution {
        server(McpRun::Remote {
            url: "https://mcp.acme.invalid/mcp".into(),
            sse: false,
        })
    }

    /// A remote server signed in to with OAuth, with the token the vendor calls `token`, or both.
    fn signed(oauth: bool, token: Option<&str>) -> McpServerContribution {
        let token = token.map(|label| McpToken {
            header: "Authorization".into(),
            value: "Bearer {token}".into(),
            label: label.into(),
            create: "https://acme.invalid/tokens".into(),
        });
        McpServerContribution {
            sign_in: Some(McpSignInSpec { oauth, token }),
            ..remote()
        }
    }

    /// A connector's row says where it runs, and what it needs for that or how it is signed in to.
    #[test]
    fn a_connectors_row_says_how_it_works() {
        let local = |program| {
            let args = Vec::new();
            server(McpRun::Local { program, args })
        };
        let package = || "acme".to_owned();
        for (server, english, russian) in [
            (
                signed(true, Some("Acme API key")),
                "Remote · OAuth or an API key",
                "Удалённый · OAuth или ключ API",
            ),
            (
                signed(true, Some("Acme token")),
                "Remote · OAuth or a token",
                "Удалённый · OAuth или токен",
            ),
            (signed(true, None), "Remote · OAuth", "Удалённый · OAuth"),
            (
                signed(false, Some("Acme API key")),
                "Remote · a token",
                "Удалённый · токен",
            ),
            (remote(), "Remote · no sign-in", "Удалённый · без входа"),
            (
                local(McpProgram::Npx(package())),
                "Local · needs Node.js",
                "Локальный · нужен Node.js",
            ),
            (
                local(McpProgram::Uvx(package())),
                "Local · needs uv",
                "Локальный · нужен uv",
            ),
            (
                local(McpProgram::Download(package())),
                "Local · downloaded",
                "Локальный · загружается",
            ),
        ] {
            assert_eq!(how_server_works(&server, Locale::En), english);
            assert_eq!(how_server_works(&server, Locale::Ru), russian);
        }
    }

    /// A connector's page says its tools and who signs in, once for every agent. What the
    /// notification says is the same.
    #[test]
    fn a_connectors_page_says_its_tools_and_who_signs_in() {
        let mut linear = signed(true, Some("Linear API key"));
        assert_eq!(tools_line(&linear, Locale::En), None);
        linear.tools = ["list_issues", "create_issue"]
            .map(|name| McpTool {
                name: name.into(),
                description: String::new(),
            })
            .to_vec();
        let tools = tools_line(&linear, Locale::Ru);
        assert_eq!(
            tools.as_deref(),
            Some("Инструменты: list_issues, create_issue")
        );
        for (server, english, russian) in [
            (
                linear,
                Some(
                    "Signing in: Sign in to Acme once, and every agent uses it: Claude Code, \
                     Codex, Cursor and every profile. A token works too.",
                ),
                Some(
                    "Вход: Войдите в Acme один раз, и им будут пользоваться все агенты: Claude \
                     Code, Codex, Cursor и каждый профиль. Подойдет и токен.",
                ),
            ),
            (
                signed(true, None),
                Some(
                    "Signing in: Sign in to Acme once, and every agent uses it: Claude Code, \
                     Codex, Cursor and every profile.",
                ),
                Some(
                    "Вход: Войдите в Acme один раз, и им будут пользоваться все агенты: Claude \
                     Code, Codex, Cursor и каждый профиль.",
                ),
            ),
            (
                signed(false, Some("Acme auth token")),
                Some(
                    "Signing in: It signs in with a Acme auth token: Use a Token… in MCP Servers.",
                ),
                Some(
                    "Вход: Вход по ключу «Acme auth token»: «Использовать токен…» в MCP-серверах.",
                ),
            ),
            (remote(), None, None),
        ] {
            let line = |locale| signing_in_line(&server, "Acme", locale);
            assert_eq!(line(Locale::En).as_deref(), english);
            assert_eq!(line(Locale::Ru).as_deref(), russian);
        }
    }
}
