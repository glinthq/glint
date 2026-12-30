//! The agents' brand colors. The ACP registry gives none: its icons are one color (`currentColor`)
//! by its rule. So Glint keeps a table, by registry id, each color read from the brand's own
//! material — its logo file, its brand page, or the site's CSS that names it — with the address it
//! was read from. The colors are used as they are, in both themes; a brand that publishes a color
//! for dark backgrounds has that one on a dark theme.
//!
//! An agent drawn black on white and white on black (a black-and-white brand)
//! takes the theme's text color; an agent the table does not know has no color
//! of its own and takes the text color too. Glint never makes one up.

use glint_agent::Agent;
use glint_theme::Appearance;
use gpui_kit::{Hsla, rgb};

/// What an agent's brand is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brand {
    /// One color (`0xRRGGBB`), and the one the brand publishes for dark
    /// backgrounds where it has one.
    Color {
        /// On a light theme, and on a dark one without `dark`.
        light: u32,
        /// On a dark theme.
        dark: Option<u32>,
    },
    /// Black on light, white on dark: the theme's text color.
    Mono,
}

/// A brand's one color.
const fn color(light: u32) -> Brand {
    Brand::Color { light, dark: None }
}

/// A brand's color, and the one it publishes for dark backgrounds.
const fn color_on_dark(light: u32, dark: u32) -> Brand {
    let dark = Some(dark);
    Brand::Color { light, dark }
}

/// The registry's agents (as of 2026-11-29) whose brands publish a color or are
/// black and white, by id, each under the address its brand was read from. Not
/// here (nothing first-party found): corust-agent, gemini, minimax-code,
/// minion-code, muse-code, nova, sigit.
const TABLE: &[(&str, Brand)] = &[
    // `--site-nav-accent`, the color of the logo's tile.
    // https://agoragentic.com/site-nav.css
    ("agoragentic-acp", color(0xE8613A)),
    // `--brand`, the same in light and dark.
    // https://ampcode.com
    ("amp-acp", color(0xF34E3F)),
    // The favicon's base shape, under its other colors.
    // https://antigravity.google/favicon.svg
    ("antigravity-acp", color(0x3186FF)),
    // `--primary` (`--augment-400`) in light and dark.
    // https://www.augmentcode.com
    ("auggie", color(0x1AA049)),
    // https://autohand.ai/favicon.svg
    ("autohand", Brand::Mono),
    // The hat's blue, and its dark-theme variant.
    // https://bob.ibm.com/icon.svg
    ("bob", color_on_dark(0x0E61FA, 0x4587FD)),
    // https://claude.com/icon.svg
    ("claude-acp", color(0xD97757)),
    // https://cline.bot/brand
    ("cline", Brand::Mono),
    // The tile's gradient starts here.
    // https://download.codebuddy.cn/web/website/83dd563b5dca63a0481155ad7d02b2e59064ac39/assets/logo.svg
    ("codebuddy-code", color(0x6C4DFF)),
    // https://openai.com/favicon.svg
    ("codex-acp", Brand::Mono),
    // Snowflake's tile, the favicon of Cortex Code's documentation.
    // https://docs.snowflake.com/images/favicon/favicon.svg
    ("cortex-code", color(0x29B5E8)),
    // https://crow-ai.dev/crow-logo.svg
    ("crow-cli", Brand::Mono),
    // https://cursor.com/marketing-static/favicon-light.svg
    ("cursor", Brand::Mono),
    // The tile on light, the mark's color on dark.
    // https://raw.githubusercontent.com/langchain-ai/deepagentsjs/refs/heads/main/.github/images/logo-light.svg
    ("deepagents", color_on_dark(0x161F34, 0x7FC8FF)),
    // The documentation's primary color and devin.ai's accent.
    // https://docs.devin.ai/cli
    ("devin", color(0x317CFF)),
    // The favicon's tile, "brand-green".
    // https://dimagent.cn/dimagent-favicon.svg
    ("dimcode", color(0x70C70E)),
    // `--brand`, and `--accent-on-dark`.
    // https://dirac.run/static/css/design-system.css
    ("dirac", color_on_dark(0x59624D, 0xC9CBBD)),
    // https://factory.com/favicon.svg
    ("factory-droid", Brand::Mono),
    // The chevron of the icon, "fast-agent, and fast-agent only".
    // https://fast-agent.ai/assets/forward/assets/icon-tile.svg
    ("fast-agent", color(0xFFB52E)),
    // https://brand.github.com/brand-identity/copilot
    ("github-copilot-cli", Brand::Mono),
    // https://mintcdn.com/zhipu-32152247/B_E8wI-eiNa1QlPV/logo/light.svg
    ("glm-acp-agent", Brand::Mono),
    // https://raw.githubusercontent.com/block/goose/HEAD/documentation/static/img/goose.svg
    ("goose", Brand::Mono),
    // https://grok.com/images/favicon.svg
    ("grok-build", Brand::Mono),
    // Where the logo's teal-to-amber gradient starts.
    // https://raw.githubusercontent.com/burin-labs/harn/HEAD/website/src/components/Logo.tsx
    ("harn", color(0x14B8A6)),
    // https://resources.jetbrains.com/storage/products/company/brand/logos/Junie_icon.svg
    ("junie", color(0x48E054)),
    // The favicon's tile, `--brand-primary`; no variant for light themes.
    // https://kilo.ai/favicon/favicon.svg
    ("kilo", color(0xFFDD00)),
    // https://raw.githubusercontent.com/getkimchi/kimchi/master/.github/assets/kimchi-logo.svg
    ("kimchi", color(0xFF521D)),
    // `--kimi-brand-1`, and the dark theme's brand color.
    // https://moonshotai.github.io/kimi-code/
    ("kimi", color_on_dark(0x0A7AFF, 0x3D95FF)),
    // https://moonshotai.github.io/kimi-code/
    ("kimi-code", color_on_dark(0x0A7AFF, 0x3D95FF)),
    // The icon's tile.
    // https://kiro.dev/icon.svg
    ("kiro", color(0x9046FF)),
    // The middle, full-width bar of the M.
    // https://mistral.ai/brand
    ("mistral-vibe", color(0xFA500F)),
    // https://raw.githubusercontent.com/anomalyco/opencode/HEAD/packages/identity/mark.svg
    ("opencode", Brand::Mono),
    // https://raw.githubusercontent.com/anomalyco/opencode/HEAD/packages/identity/mark.svg
    ("opencode-v2", Brand::Mono),
    // https://pi.dev/favicon.svg
    ("pi-acp", Brand::Mono),
    // https://poolside.ai/favicon/favicon.svg
    ("poolside", color(0x4137FF)),
    // https://qoder.com/favIcon.svg
    ("qoder", Brand::Mono),
    // https://raw.githubusercontent.com/QwenLM/qwen-code/HEAD/packages/desktop/bootstrap/qwen-code-logo.svg
    ("qwen-code", color(0x082DFF)),
    // `--brand`; its logos are pictures.
    // https://stakpak.dev/landing-static/app-doURlM7Z.css
    ("stakpak", color(0x1983A0)),
    // https://raw.githubusercontent.com/vinhnx/VTCode/main/resources/logo/vt_code_adaptive.svg
    ("vtcode", Brand::Mono),
];

/// The brand of the registry's agent `id`, if the table knows it.
pub fn brand(id: &str) -> Option<Brand> {
    let known = TABLE.iter().find(|(known, _)| *known == id);
    known.map(|(_, brand)| *brand)
}

/// The color the registry's agent `id` is drawn in on a theme of
/// `appearance` whose text color is `text`: its brand's, as the brand gives
/// it; `text` for a black-and-white brand or one the table does not know.
pub fn color_of(id: &str, appearance: Appearance, text: Hsla) -> Hsla {
    match brand(id) {
        Some(Brand::Color { light, dark }) => {
            let hex = match (appearance, dark) {
                (Appearance::Dark, Some(dark)) => dark,
                _ => light,
            };
            rgb(hex).into()
        }
        Some(Brand::Mono) | None => text,
    }
}

/// The color `agent`'s name and one-color mark are drawn in: the built-in
/// agents in their makers' colors as their marks' files draw them (Claude's
/// Clay; OpenAI's and Cursor's black or white), an added agent by the table.
pub fn agent_color(agent: Agent, appearance: Appearance, text: Hsla) -> Hsla {
    match agent {
        Agent::Claude => glint_ui::AgentMark::Claude.color(appearance),
        Agent::Codex => glint_ui::AgentMark::OpenAi.color(appearance),
        Agent::Cursor => glint_ui::AgentMark::Cursor.color(appearance),
        Agent::Added(added) => color_of(added.id(), appearance, text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name is drawn in its brand's own color, on a dark theme in the one the brand has for
    /// dark backgrounds. A black-and-white brand, and an agent the table does not know, take the
    /// theme's text color. The table is in the order of its ids, so none is there twice.
    #[test]
    fn each_brand_has_its_colour_in_both_themes() {
        let text = 0xFAFAFA;
        let added = |id: &str| Agent::added(id, "An agent");
        for (agent, light, dark) in [
            (Agent::Claude, 0xD97757, 0xD97757),
            // In their marks' black or white.
            (Agent::Codex, 0x000000, 0xFFFFFF),
            (Agent::Cursor, 0x26251E, 0xEDECEC),
            (added("auggie"), 0x1AA049, 0x1AA049),
            (added("bob"), 0x0E61FA, 0x4587FD),
            (added("opencode"), text, text),
            (added("my-own-agent"), text, text),
        ] {
            for (look, color) in [(Appearance::Light, light), (Appearance::Dark, dark)] {
                let drawn = agent_color(agent, look, rgb(text).into());
                assert_eq!(drawn, rgb(color).into(), "{agent:?} on {look:?}");
            }
        }
        assert!(TABLE.is_sorted_by(|(a, _), (b, _)| a < b));
    }
}
