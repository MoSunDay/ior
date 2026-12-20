//! The `[ui]` configuration section: cross-platform CUI self-drawn renderer,
//! liquid glass theme mode, opacity, Siri fluid animation, frame rate, HiDPI
//! scaling override, and voice overlay docking strategy.

use crate::value::{Table, Value};

/// `[ui].renderer`: floating overlay renderer selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiRenderer {
    /// `"cui"` (default): self-drawn cross-platform CUI surface rendered by
    /// `ior-cui` directly to a transparent window without OS toolkit widgets.
    #[default]
    Cui,
    /// `"native"`: legacy host renderer (`fcitx5 classicui` on Linux, minimal
    /// fallback path on macOS) preserved for instant rollback compatibility.
    Native,
}

impl UiRenderer {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            UiRenderer::Cui => "cui",
            UiRenderer::Native => "native",
        }
    }

    /// Parses `"cui"` or `"native"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "cui" => Some(UiRenderer::Cui),
            "native" => Some(UiRenderer::Native),
            _ => None,
        }
    }
}

/// `[ui].theme`: liquid glass color palette mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiTheme {
    /// `"auto"` (default): follow host OS dark/light appearance.
    #[default]
    Auto,
    /// `"dark"`: frosted dark liquid glass.
    Dark,
    /// `"light"`: frosted light liquid glass.
    Light,
}

impl UiTheme {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            UiTheme::Auto => "auto",
            UiTheme::Dark => "dark",
            UiTheme::Light => "light",
        }
    }

    /// Parses `"auto"` | `"dark"` | `"light"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "auto" => Some(UiTheme::Auto),
            "dark" => Some(UiTheme::Dark),
            "light" => Some(UiTheme::Light),
            _ => None,
        }
    }
}

/// `[ui].voice_dock`: placement strategy for voice dictation & OpenCoder overlays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceDock {
    /// `"bottom_center"` (default): Siri-style floating dock anchored near the
    /// bottom center of the active display so window switches never jitter it.
    #[default]
    BottomCenter,
    /// `"caret"`: anchor near the active text caret when coordinates exist.
    Caret,
}

impl VoiceDock {
    /// Canonical TOML string.
    pub fn as_str(self) -> &'static str {
        match self {
            VoiceDock::BottomCenter => "bottom_center",
            VoiceDock::Caret => "caret",
        }
    }

    /// Parses `"bottom_center"` or `"caret"`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "bottom_center" => Some(VoiceDock::BottomCenter),
            "caret" => Some(VoiceDock::Caret),
            _ => None,
        }
    }
}

/// The `[ui]` section controlling CUI rendering, glass style, and Siri motion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiConfig {
    /// Overlay renderer backend (`"cui"` | `"native"`, default `"cui"`).
    pub renderer: UiRenderer,
    /// Color theme (`"auto"` | `"dark"` | `"light"`, default `"auto"`).
    pub theme: UiTheme,
    /// Card surface opacity percentage (`50..=100`, default `90`).
    pub opacity: u32,
    /// Show the Siri-inspired fluid orb and reactive silk audio wave (`true`).
    pub siri_orb: bool,
    /// Target animation frame rate while voice/OpenCoder animates (`15..=120`, default `60`).
    pub animation_fps: u32,
    /// User scale factor percentage applied on top of display scale (`75..=250`, default `100`).
    pub scale_percent: u32,
    /// Voice/OpenCoder overlay placement (`"bottom_center"` | `"caret"`).
    pub voice_dock: VoiceDock,
}

impl Default for UiConfig {
    fn default() -> Self {
        UiConfig {
            renderer: UiRenderer::Cui,
            theme: UiTheme::Auto,
            opacity: 90,
            siri_orb: true,
            animation_fps: 60,
            scale_percent: 100,
            voice_dock: VoiceDock::BottomCenter,
        }
    }
}

/// Renders `[ui]` into a Value table with canonical key order.
pub(crate) fn ui_table(ui: &UiConfig) -> Table {
    let mut table = Table::new();
    table.insert("renderer".into(), Value::Str(ui.renderer.as_str().into()));
    table.insert("theme".into(), Value::Str(ui.theme.as_str().into()));
    table.insert("opacity".into(), Value::Int(i64::from(ui.opacity)));
    table.insert("siri_orb".into(), Value::Bool(ui.siri_orb));
    table.insert(
        "animation_fps".into(),
        Value::Int(i64::from(ui.animation_fps)),
    );
    table.insert(
        "scale_percent".into(),
        Value::Int(i64::from(ui.scale_percent)),
    );
    table.insert(
        "voice_dock".into(),
        Value::Str(ui.voice_dock.as_str().into()),
    );
    table
}
