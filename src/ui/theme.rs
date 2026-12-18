use std::borrow::Cow;
use std::cell::Cell;

use gpui::{AssetSource, Hsla, SharedString, WindowAppearance, rgb, rgba};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub back: Hsla,
    pub side: Hsla,
    pub card: Hsla,
    pub line: Hsla,
    pub row: Hsla,
    pub field: Hsla,
    pub hover: Hsla,
    pub text: Hsla,
    pub soft: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub mark: Hsla,
    pub badge: Hsla,
    pub tint: Hsla,
    pub tint_strong: Hsla,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub primary_hover: Hsla,
    pub ghost_bg: Hsla,
    pub ghost_line: Hsla,
    pub avatar: Hsla,
    pub track: Hsla,
    pub track_on: Hsla,
    pub knob: Hsla,
    pub mine: Hsla,
    pub theirs: Hsla,
    pub good: Hsla,
    pub blue: Hsla,
    pub chart_coral: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub bad_tint: Hsla,
    pub dots: Hsla,
}

fn c(v: u32) -> Hsla {
    rgb(v).into()
}

fn a(v: u32) -> Hsla {
    rgba(v).into()
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            back: c(0x000000),
            side: c(0x000000),
            card: c(0x0b0c0e),
            line: c(0x191b1f),
            row: c(0x16181b),
            field: c(0x3a3d42),
            hover: c(0x15171a),
            text: c(0xe9eaed),
            soft: c(0x9aa1ad),
            faint: c(0x6b717c),
            accent: c(0xff2bd6),
            mark: c(0xff2bd6),
            badge: c(0xff2bd6),
            tint: a(0xff2bd624),
            tint_strong: a(0xff2bd629),
            primary: c(0xff2bd6),
            on_primary: c(0xffffff),
            primary_hover: c(0xff6be2),
            ghost_bg: a(0x00000000),
            ghost_line: c(0x3a3d42),
            avatar: c(0x1a1c20),
            track: c(0x1d2024),
            track_on: c(0xff2bd6),
            knob: c(0x6b717c),
            mine: c(0x2e1a14),
            theirs: c(0x1a1c20),
            good: c(0x6fd39c),
            blue: c(0x5b9cf6),
            chart_coral: c(0xff2bd6),
            warn: c(0xf2c25c),
            bad: c(0xff8a80),
            bad_tint: a(0xff8a8022),
            dots: c(0x3a3d42),
        }
    } else {
        Palette {
            dark,
            back: c(0xffffff),
            side: c(0xf7f8fa),
            card: c(0xffffff),
            line: c(0xeceef1),
            row: c(0xeef0f3),
            field: c(0xd0d4da),
            hover: c(0xf1f3f6),
            text: c(0x16181d),
            soft: c(0x5d6470),
            faint: c(0x6b717c),
            accent: c(0xff2bd6),
            mark: c(0xff2bd6),
            badge: c(0xb00e90),
            tint: a(0xff2bd624),
            tint_strong: a(0xff2bd629),
            primary: c(0xff2bd6),
            on_primary: c(0xffffff),
            primary_hover: c(0xff6be2),
            ghost_bg: c(0xffffff),
            ghost_line: c(0xd5d9df),
            avatar: c(0xf1f3f6),
            track: c(0xe3e6eb),
            track_on: c(0xff2bd6),
            knob: c(0x9aa1ad),
            mine: c(0xffe7de),
            theirs: c(0xf1f3f6),
            good: c(0x1b7f4b),
            blue: c(0x2f6fd6),
            chart_coral: c(0xff2bd6),
            warn: c(0x8a5a00),
            bad: c(0xb3261e),
            bad_tint: a(0xb3261e17),
            dots: c(0xd0d4da),
        }
    }
}

thread_local! {
    static CURRENT: Cell<Palette> = Cell::new(palette(true));
}

pub fn set(dark: bool) -> Palette {
    let p = palette(dark);
    CURRENT.with(|c| c.set(p));
    p
}

pub fn p() -> Palette {
    CURRENT.with(|c| c.get())
}

pub fn forced(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "dark" => Some(true),
        "light" => Some(false),
        _ => None,
    }
}

pub fn chosen(look: &str) -> Option<bool> {
    forced(Some(look)).or_else(|| forced(std::env::var("SLF_APPEARANCE").ok().as_deref()))
}

pub fn is_dark(forced: Option<bool>, system: WindowAppearance) -> bool {
    forced.unwrap_or(matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark))
}

pub struct Assets;

fn own(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        "slf/home.svg" => include_bytes!("../../assets/icons/home.svg"),
        "slf/copy.svg" => include_bytes!("../../assets/icons/copy.svg"),
        "slf/listen.svg" => include_bytes!("../../assets/icons/listen.svg"),
        "slf/stop.svg" => include_bytes!("../../assets/icons/stop.svg"),
        "slf/retry.svg" => include_bytes!("../../assets/icons/retry.svg"),
        "slf/thumbs-up.svg" => include_bytes!("../../assets/icons/thumbs-up.svg"),
        "slf/thumbs-down.svg" => include_bytes!("../../assets/icons/thumbs-down.svg"),
        "slf/documents.svg" => include_bytes!("../../assets/icons/documents.svg"),
        "slf/sidebar.svg" => include_bytes!("../../assets/icons/sidebar.svg"),
        "slf/insights.svg" => include_bytes!("../../assets/icons/insights.svg"),
        "slf/plus.svg" => include_bytes!("../../assets/icons/plus.svg"),
        "slf/waiting.svg" => include_bytes!("../../assets/icons/waiting.svg"),
        "slf/ask.svg" => include_bytes!("../../assets/icons/ask.svg"),
        "slf/write.svg" => include_bytes!("../../assets/icons/write.svg"),
        "slf/learned.svg" => include_bytes!("../../assets/icons/learned.svg"),
        "slf/settings.svg" => include_bytes!("../../assets/icons/settings.svg"),
        "slf/about.svg" => include_bytes!("../../assets/icons/about.svg"),
        "slf/logo.svg" => include_bytes!("../../assets/brand/logo.svg"),
        "slf/trash.svg" => include_bytes!("../../assets/icons/trash.svg"),
        "slf/lock.svg" => include_bytes!("../../assets/icons/lock.svg"),
        "slf/check.svg" => include_bytes!("../../assets/icons/check.svg"),
        "slf/openai.svg" => include_bytes!("../../assets/icons/openai.svg"),
        "slf/claude.svg" => include_bytes!("../../assets/icons/claude.svg"),
        "slf/qwen.svg" => include_bytes!("../../assets/icons/qwen.svg"),
        "slf/cohere.svg" => include_bytes!("../../assets/icons/cohere.svg"),
        "slf/meta.svg" => include_bytes!("../../assets/icons/meta.svg"),
        "slf/mistral.svg" => include_bytes!("../../assets/icons/mistral.svg"),
        "slf/gemma.svg" => include_bytes!("../../assets/icons/gemma.svg"),
        "slf/ollama.svg" => include_bytes!("../../assets/icons/ollama.svg"),
        "slf/deepseek.svg" => include_bytes!("../../assets/icons/deepseek.svg"),
        "slf/openrouter.svg" => include_bytes!("../../assets/icons/openrouter.svg"),
        "slf/anthropic.svg" => include_bytes!("../../assets/icons/anthropic.svg"),
        _ => return None,
    })
}

#[cfg(test)]
pub const ICONS: [&str; 20] = ["home", "waiting", "ask", "write", "learned", "settings", "about", "trash", "lock", "check", "openai", "claude", "qwen", "meta", "mistral", "gemma", "ollama", "deepseek", "openrouter", "anthropic"];

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = own(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_component_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_follows_the_system_unless_forced() {
        assert_eq!(forced(None), None);
        assert_eq!(forced(Some("light")), Some(false));
        assert_eq!(forced(Some("Dark")), Some(true));
        assert_eq!(forced(Some("blue")), None);
        assert!(is_dark(None, WindowAppearance::Dark));
        assert!(!is_dark(None, WindowAppearance::Light));
        assert!(!is_dark(Some(false), WindowAppearance::VibrantDark));
        assert!(set(false).primary == c(0xff2bd6));
        assert_eq!(p().on_primary, c(0x16181d));
        assert_eq!(set(true).primary, c(0xff2bd6));
    }

    #[test]
    fn own_icons_are_embedded() {
        for name in ICONS {
            let path = format!("slf/{name}.svg");
            assert!(Assets.load(&path).unwrap().is_some_and(|b| !b.is_empty()), "{path}");
        }
    }
}
