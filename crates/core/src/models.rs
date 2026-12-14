//! Persisted user data models.

use crate::fuzzy::Sensitivity;
use crate::ranking::Frecency;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Snippet {
    #[serde(default = "new_id")]
    pub id: String,
    pub name: String,
    pub text: String,
    #[serde(default)]
    pub keyword: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl Snippet {
    pub fn new(name: &str, text: &str, keyword: &str) -> Self {
        Snippet { id: new_id(), name: name.into(), text: text.into(), keyword: keyword.into(), tags: vec![] }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Quicklink {
    #[serde(default = "new_id")]
    pub id: String,
    pub name: String,
    pub link: String,
    /// Bundle path/name of the app to open with (None = default handler).
    #[serde(default)]
    pub open_with: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub pinned: bool,
}

impl Quicklink {
    pub fn new(name: &str, link: &str) -> Self {
        Quicklink { id: new_id(), name: name.into(), link: link.into(), open_with: None, icon: None, pinned: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Note {
    #[serde(default = "new_id")]
    pub id: String,
    pub text: String,
    pub created: i64,
    pub modified: i64,
    /// Pin time; `None` = not pinned. Pin order is ascending `pinned_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at: Option<i64>,
    /// Deletion time; `Some` = in Recently Deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
}

impl Note {
    pub fn title(&self) -> String {
        crate::notes::display_title(self)
    }
}

/// One Ask AI conversation, persisted in `chats.json` so it can sync between Macs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Chat {
    #[serde(default = "new_id")]
    pub id: String,
    /// First question, shortened.
    pub title: String,
    /// (question, answer) pairs in order.
    pub turns: Vec<(String, String)>,
    /// Unix seconds of the last answer.
    pub updated: i64,
}

/// Most conversations kept.
pub const MAX_CHATS: usize = 200;

impl Chat {
    pub fn new(id: String, turns: Vec<(String, String)>, updated: i64) -> Chat {
        let title = turns.first().map(|(q, _)| q.trim().chars().take(80).collect()).unwrap_or_default();
        Chat { id, title, turns, updated }
    }
}

/// Insert or replace the chat with this id, newest first, capped at `MAX_CHATS`.
pub fn upsert_chat(chats: &mut Vec<Chat>, chat: Chat) {
    chats.retain(|c| c.id != chat.id);
    chats.insert(0, chat);
    chats.sort_by_key(|c| std::cmp::Reverse(c.updated));
    chats.truncate(MAX_CHATS);
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ClipKind {
    Text,
    Link,
    Color,
    File,
    Image,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClipEntry {
    #[serde(default = "new_id")]
    pub id: String,
    pub kind: ClipKind,
    /// Text content, file path(s) joined by newlines, or image file name.
    pub content: String,
    #[serde(default)]
    pub title: Option<String>,
    pub copied_at: i64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub source_app: Option<String>,
    #[serde(default)]
    pub times_copied: u32,
    /// Image size, if an image.
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
}

impl ClipEntry {
    pub fn classify_text(s: &str) -> ClipKind {
        let t = s.trim();
        // "#123" and "#cafe" are issue numbers and hashtags far more often than colours: a hex
        // colour on the clipboard needs 6 or 8 digits.
        let short_hex = t.strip_prefix('#').is_some_and(|h| !matches!(h.len(), 6 | 8));
        if !short_hex && crate::color::Rgba::parse(t).is_some() {
            ClipKind::Color
        } else if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
            ClipKind::Link
        } else {
            ClipKind::Text
        }
    }
    pub fn display_title(&self) -> String {
        if let Some(t) = &self.title {
            return t.clone();
        }
        match self.kind {
            ClipKind::Image => crate::i18n::trf("Image ({w}×{h})", &[("w", &self.width.to_string()), ("h", &self.height.to_string())]),
            ClipKind::File => {
                let first = self.content.lines().next().unwrap_or("");
                let name = std::path::Path::new(first).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let n = self.content.lines().count();
                if n > 1 {
                    format!("{name} and {} more", n - 1)
                } else {
                    name
                }
            }
            _ => {
                // Lazy: a clipboard entry can hold 200 KB and this runs for every row on every frame.
                let mut out = String::new();
                let mut n = 0;
                'words: for (i, word) in self.content.split_whitespace().enumerate() {
                    if i > 0 {
                        out.push(' ');
                        n += 1;
                        if n >= 120 {
                            break;
                        }
                    }
                    for c in word.chars() {
                        if n >= 120 {
                            break 'words;
                        }
                        out.push(c);
                        n += 1;
                    }
                }
                out
            }
        }
    }
}

/// Clipboard retention policy.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Retention {
    Day,
    Week,
    #[default]
    Month,
    ThreeMonths,
    Year,
    Unlimited,
}

impl Retention {
    pub fn secs(&self) -> Option<i64> {
        Some(match self {
            Retention::Day => 86400,
            Retention::Week => 7 * 86400,
            Retention::Month => 30 * 86400,
            Retention::ThreeMonths => 90 * 86400,
            Retention::Year => 365 * 86400,
            Retention::Unlimited => return None,
        })
    }
    pub const ALL: [Retention; 6] =
        [Retention::Day, Retention::Week, Retention::Month, Retention::ThreeMonths, Retention::Year, Retention::Unlimited];
    pub fn label(&self) -> &'static str {
        match self {
            Retention::Day => "1 Day",
            Retention::Week => "7 Days",
            Retention::Month => "1 Month",
            Retention::ThreeMonths => "3 Months",
            Retention::Year => "1 Year",
            Retention::Unlimited => "Unlimited",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

/// Per-command user configuration (alias, hotkey, enabled).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CommandConfig {
    #[serde(default)]
    pub alias: Option<String>,
    /// Hotkey string like "Alt+Shift+KeyL" (global-hotkey format).
    #[serde(default)]
    pub hotkey: Option<String>,
    #[serde(default)]
    pub disabled: bool,
}

/// Hotkeys bound out of the box; the user can change or remove them in Settings.
pub const DEFAULT_HOTKEYS: &[(&str, &str)] = &[("builtin:clipboard-history", "Control+KeyV")];

/// Where Ask AI sends its questions.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum AiProvider {
    /// Any server speaking the OpenAI chat-completions API: Ollama, LM Studio, OpenAI, OpenRouter…
    #[default]
    OpenAiCompatible,
    /// Anthropic's Messages API with an API key.
    Anthropic,
    /// The Claude Code command-line tool, signed in with the user's own Claude subscription.
    ClaudeCode,
    /// Sign in with ChatGPT: the OAuth flow and backend the Codex CLI uses, with the user's ChatGPT plan.
    ChatGpt,
}

/// Where quick capture writes in Notion. The integration token is never part of the settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct NotionTarget {
    pub id: String,
    /// `"page"` or `"data_source"`.
    pub kind: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, remote = "Self")]
pub struct Settings {
    /// Interface language: `"system"` (follow macOS) or a `crate::i18n::Lang` code. Local to this Mac.
    pub language: String,
    pub launcher_hotkey: String,
    pub theme: Theme,
    /// Name of the selected custom theme (see `themes.json`); `None` follows `theme`.
    pub custom_theme: Option<String>,
    pub compact_mode: bool,
    pub sensitivity: Sensitivity,
    pub clipboard_enabled: bool,
    pub clipboard_retention: Retention,
    pub clipboard_ignored_apps: Vec<String>,
    pub snippet_expansion: bool,
    pub snippet_disabled_apps: Vec<String>,
    pub script_directories: Vec<String>,
    pub file_search_in_root: bool,
    /// Also match the text inside files, not only their names (Spotlight does both).
    pub file_search_content: bool,
    pub rem_px: f64,
    pub window_gap: f64,
    /// Automatic window tiling. Off until the user turns it on: it moves their windows.
    pub tiling_enabled: bool,
    /// Layout 1-4 used on displays without their own (see `tiling_display_layouts`).
    pub tiling_layout: u8,
    /// Layout 1-4 per display, keyed by the display's index in the screen list.
    #[serde(deserialize_with = "lenient_map")]
    pub tiling_display_layouts: HashMap<String, u8>,
    /// "Space": margin and gap between tiled windows, in points.
    pub tiling_gap: f64,
    /// Bundle ids of apps whose windows are never tiled.
    pub tiling_excluded: Vec<String>,
    /// Raise the window under the pointer after the pointer rests on it.
    pub tiling_hover_activate: bool,
    /// Draw a border around the focused tiled window.
    pub tiling_border: bool,
    /// Show a small bar of actions above a tiled window when the pointer rests on its top edge.
    pub tiling_quick_actions: bool,
    /// Colour of that border, `#rrggbb`.
    pub tiling_border_color: String,
    pub fallback_search_url: String,
    pub favorites: Vec<String>,
    #[serde(deserialize_with = "lenient_map")]
    pub commands: HashMap<String, CommandConfig>,
    pub show_menu_bar_icon: bool,
    /// Show what any app plays (macOS Now Playing: browsers, Spotify, Music, Podcasts, VLC...) in a
    /// pill at the notch, read through the bundled mediaremote-adapter helper. Off until the user
    /// turns it on; the helper runs only while it is on and needs no permission.
    pub now_playing: bool,
    pub quit_all_excluded: Vec<String>,
    pub ai_provider: AiProvider,
    pub ai_base_url: String,
    pub ai_model: String,
    /// Model for the Anthropic API (the OpenAI-compatible model name lives in `ai_model`).
    pub anthropic_model: String,
    /// Model alias for Claude Code (kept apart from `anthropic_model`, whose names are different).
    pub claude_code_model: String,
    /// Model for Sign in with ChatGPT; empty means the default.
    pub chatgpt_model: String,
    pub launch_at_login: bool,
    pub onboarded: bool,
    /// Tap a key while dragging files to open a wheel of conversions or actions.
    pub drop_wheel: bool,
    /// "Shift", "Control", "Option" or "Command".
    pub wheel_convert_key: String,
    pub wheel_actions_key: String,
    pub wheel_tools_key: String,
    /// Key tapped during a TEXT drag to open the Translate wheel. Not Shift: Shift extends the selection.
    pub wheel_translate_key: String,
    /// Opt-in: Return on a Finder selection opens the Convert wheel (needs Accessibility).
    pub enter_on_finder: bool,
    /// Target languages on the Translate wheel (names the model understands).
    pub translate_languages: Vec<String>,
    pub translate_output: TranslateOutput,
    /// Show a glow on the text while it is being translated.
    pub translate_effect: bool,
    /// Provider that translates; `None` follows the chat provider.
    pub translate_provider: Option<AiProvider>,
    /// Model of `translate_provider` used to translate; empty = the model configured for it.
    /// Ignored while `translate_provider` is `None`.
    pub translate_model: String,
    /// Translate with Apple's on-device Translation framework (macOS 26+) instead of an AI provider.
    pub translate_apple: bool,
    /// Check GitHub for new stable releases (off = never touch the network).
    pub update_check: bool,
    pub update_install: UpdateInstall,
    /// Version the user chose to skip.
    pub update_skipped: Option<String>,
    /// Unix seconds of the last automatic check.
    pub update_last_check: Option<i64>,
    /// Page or data source Notion quick capture writes to.
    #[serde(default)]
    pub notion_target: Option<NotionTarget>,
    /// Root folder of the Obsidian vault the integration uses (its folder name is the vault name).
    #[serde(default)]
    pub obsidian_vault: Option<PathBuf>,
    /// Zoom of the Notes window text (1.0 = actual size).
    pub notes_zoom: f64,
    /// Notes: Esc only gives up the keyboard focus instead of closing the window.
    pub notes_escape_loses_focus: bool,
    /// Notes: show a toggle button for the Notes window in the menu bar.
    pub notes_menu_bar_button: bool,
    /// Run Raycast extensions installed in ~/.config/raycast/extensions (off: that folder is never read).
    #[serde(default)]
    pub run_raycast_extensions: bool,
    /// Folder names of installed Raycast extensions the user switched off (extensions are on by default).
    #[serde(default)]
    pub raycast_extensions_disabled: Vec<String>,
    /// Notes: show the Format Bar at the bottom of the window (on by default; a file that
    /// lacks the key loads as on, an explicit `false` stays off).
    #[serde(default = "default_notes_format_bar")]
    pub notes_format_bar: bool,
    /// Id of the note that was open last; the window reopens on it.
    pub notes_last: Option<String>,
    /// Screenshots and screen recording.
    pub capture: crate::capture::CaptureSettings,
    /// Sync data with other Macs through the iCloud Drive folder (off until the user turns it on;
    /// stays on each Mac).
    pub sync_enabled: bool,
}

impl Serialize for Settings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Settings::serialize(self, s)
    }
}

/// Reads settings field by field: a value this build cannot read (a variant added by a newer build,
/// a wrong type) resets only that field to its default instead of failing the whole file, which
/// would set every setting aside (and, through sync, block settings sync for good).
impl<'de> Deserialize<'de> for Settings {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        lenient_fields(d, Settings::deserialize)
    }
}

/// Reads a JSON object into `T` with `strict` (the derived, all-or-nothing reader): when that fails,
/// each key that cannot be read on its own is dropped (so it takes its default) and the rest is kept.
pub(crate) fn lenient_fields<'de, T, D: serde::Deserializer<'de>>(
    d: D,
    strict: impl Fn(serde_json::Value) -> Result<T, serde_json::Error>,
) -> Result<T, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let serde_json::Value::Object(mut map) = v else {
        return Err(serde::de::Error::custom("expected a JSON object"));
    };
    if let Ok(s) = strict(serde_json::Value::Object(map.clone())) {
        return Ok(s);
    }
    let keys: Vec<String> = map.keys().cloned().collect();
    for k in keys {
        let one = serde_json::Value::Object(std::iter::once((k.clone(), map[&k].clone())).collect());
        if strict(one).is_err() {
            map.remove(&k);
        }
    }
    strict(serde_json::Value::Object(map)).map_err(serde::de::Error::custom)
}

/// A map whose unreadable entries are dropped one by one instead of failing the whole map.
fn lenient_map<'de, D: serde::Deserializer<'de>, V: serde::de::DeserializeOwned>(d: D) -> Result<HashMap<String, V>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let serde_json::Value::Object(map) = v else {
        return Err(serde::de::Error::custom("expected a JSON object"));
    };
    Ok(map.into_iter().filter_map(|(k, v)| serde_json::from_value(v).ok().map(|v| (k, v))).collect())
}

/// What happens with a finished translation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum TranslateOutput {
    /// Replace the selection in place where possible (editable field, Safari/Chromium page),
    /// otherwise show the Ferrocast window.
    #[default]
    Auto,
    /// Show it in a Ferrocast window (and keep it on the clipboard).
    Show,
    /// Paste it over the selection in the app the text came from.
    Replace,
    /// Only put it on the clipboard.
    Copy,
}

/// How a found update is installed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum UpdateInstall {
    Automatic,
    #[default]
    AskFirst,
}

fn default_notes_format_bar() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: "system".into(),
            launcher_hotkey: "Alt+Space".into(),
            theme: Theme::System,
            custom_theme: None,
            compact_mode: false,
            sensitivity: Sensitivity::Medium,
            clipboard_enabled: true,
            clipboard_retention: Retention::Month,
            clipboard_ignored_apps: vec![
                "com.agilebits.onepassword7".into(),
                "com.1password.1password".into(),
                "com.apple.keychainaccess".into(),
            ],
            snippet_expansion: true,
            snippet_disabled_apps: vec!["com.1password.1password".into(), "com.apple.keychainaccess".into()],
            script_directories: vec![],
            file_search_in_root: true,
            file_search_content: true,
            rem_px: 16.0,
            window_gap: 0.0,
            tiling_enabled: false,
            tiling_layout: 1,
            tiling_display_layouts: HashMap::new(),
            tiling_gap: 8.0,
            tiling_excluded: vec![],
            tiling_hover_activate: false,
            tiling_border: false,
            tiling_quick_actions: false,
            tiling_border_color: "#59d499".into(),
            fallback_search_url: "https://www.google.com/search?q={argument name=\"query\"}".into(),
            favorites: vec![],
            commands: HashMap::new(),
            show_menu_bar_icon: true,
            now_playing: false,
            quit_all_excluded: vec!["Finder".into()],
            ai_provider: AiProvider::default(),
            ai_base_url: crate::ai::DEFAULT_BASE_URL.into(),
            ai_model: crate::ai::DEFAULT_MODEL.into(),
            anthropic_model: String::new(),
            claude_code_model: String::new(),
            chatgpt_model: String::new(),
            launch_at_login: false,
            onboarded: false,
            drop_wheel: true,
            wheel_convert_key: "Shift".into(),
            wheel_actions_key: "Control".into(),
            wheel_tools_key: "Command".into(),
            wheel_translate_key: "Command".into(),
            enter_on_finder: false,
            translate_languages: crate::translate::DEFAULT_LANGUAGES.iter().map(|s| s.to_string()).collect(),
            translate_output: TranslateOutput::default(),
            translate_effect: true,
            translate_provider: None,
            translate_model: String::new(),
            translate_apple: false,
            update_check: true,
            update_install: UpdateInstall::default(),
            update_skipped: None,
            update_last_check: None,
            notion_target: None,
            obsidian_vault: None,
            notes_zoom: 1.0,
            notes_escape_loses_focus: false,
            notes_menu_bar_button: false,
            run_raycast_extensions: false,
            raycast_extensions_disabled: Vec::new(),
            notes_format_bar: default_notes_format_bar(),
            notes_last: None,
            capture: crate::capture::CaptureSettings::default(),
            sync_enabled: false,
        }
    }
}

impl Settings {
    pub fn alias(&self, id: &str) -> Option<&str> {
        self.commands.get(id).and_then(|c| c.alias.as_deref()).filter(|a| !a.is_empty())
    }
    /// Effective hotkey: the user's choice, else the built-in default. An empty
    /// string means the user removed the hotkey on purpose.
    pub fn hotkey(&self, id: &str) -> Option<&str> {
        match self.commands.get(id).and_then(|c| c.hotkey.as_deref()) {
            Some(h) => Some(h).filter(|a| !a.is_empty()),
            None => DEFAULT_HOTKEYS.iter().chain(crate::tiling::DEFAULT_HOTKEYS).find(|(c, _)| *c == id).map(|(_, h)| *h),
        }
    }
    pub fn is_disabled(&self, id: &str) -> bool {
        self.commands.get(id).is_some_and(|c| c.disabled)
    }
    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|f| f == id)
    }
    pub fn toggle_favorite(&mut self, id: &str) {
        if let Some(i) = self.favorites.iter().position(|f| f == id) {
            self.favorites.remove(i);
        } else {
            self.favorites.push(id.to_string());
        }
    }
    /// Move a favorite by `delta` positions.
    pub fn move_favorite(&mut self, id: &str, delta: isize) {
        if let Some(i) = self.favorites.iter().position(|f| f == id) {
            let j = (i as isize + delta).clamp(0, self.favorites.len() as isize - 1) as usize;
            let v = self.favorites.remove(i);
            self.favorites.insert(j, v);
        }
    }
    pub fn command_mut(&mut self, id: &str) -> &mut CommandConfig {
        self.commands.entry(id.to_string()).or_default()
    }
}

/// Everything persisted, grouped by file.
#[derive(Debug, Default)]
pub struct Data {
    pub settings: Settings,
    pub snippets: Vec<Snippet>,
    pub quicklinks: Vec<Quicklink>,
    pub notes: Vec<Note>,
    pub clipboard: Vec<ClipEntry>,
    pub frecency: Frecency,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_enum_value_resets_only_that_field() {
        let json = r#"{"theme":"Sepia","compact_mode":true,"launcher_hotkey":"Ctrl+Space","sensitivity":"Nope","ai_provider":"Gemini","clipboard_retention":"Decade"}"#;
        let s: Settings = serde_json::from_str(json).expect("an unknown variant must not fail the whole file");
        let d = Settings::default();
        assert_eq!(s.theme, d.theme, "the unknown field takes its default");
        assert_eq!(s.sensitivity, d.sensitivity);
        assert_eq!(s.ai_provider, d.ai_provider);
        assert_eq!(s.clipboard_retention, d.clipboard_retention);
        assert!(s.compact_mode, "readable fields are kept");
        assert_eq!(s.launcher_hotkey, "Ctrl+Space");
        // a wrongly typed field is also only reset
        let s: Settings = serde_json::from_str(r#"{"rem_px":"big","compact_mode":true}"#).unwrap();
        assert_eq!(s.rem_px, d.rem_px);
        assert!(s.compact_mode);
        // a file that is not an object is still an error
        assert!(serde_json::from_str::<Settings>("[1]").is_err());
        // valid values round-trip
        let ok = Settings { theme: Theme::Light, ..Default::default() };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&ok).unwrap()).unwrap();
        assert_eq!(back, ok);
    }

    #[test]
    fn enter_on_finder_is_off_by_default_and_old_settings_files_still_load() {
        assert!(!Settings::default().enter_on_finder);
        let old = r#"{"launcher_hotkey":"Alt+Space","compact_mode":true,"drop_wheel":false}"#;
        let s: Settings = serde_json::from_str(old).expect("a settings.json without the field loads");
        assert!(!s.enter_on_finder);
        assert!(s.compact_mode, "other fields are still read");
        let on: Settings = serde_json::from_str(r#"{"enter_on_finder":true}"#).unwrap();
        assert!(on.enter_on_finder);
        let round: Settings = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert!(round.enter_on_finder);
    }

    #[test]
    fn notion_target_is_optional_in_old_files_and_survives_a_round_trip() {
        let old = r#"{"launcher_hotkey":"Alt+Space","compact_mode":true}"#;
        let s: Settings = serde_json::from_str(old).expect("a settings.json without notion_target loads");
        assert_eq!(s.notion_target, None);
        let t = NotionTarget { id: "abc".into(), kind: "data_source".into(), title: "Inbox".into() };
        let with = Settings { notion_target: Some(t.clone()), ..Default::default() };
        let json = serde_json::to_string(&with).unwrap();
        assert!(!json.contains("token"), "no token field in settings.json");
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.notion_target, Some(t));
    }

    #[test]
    fn obsidian_vault_is_optional_in_old_files_and_persists_as_a_path() {
        let old = r#"{"launcher_hotkey":"Alt+Space","compact_mode":true}"#;
        let s: Settings = serde_json::from_str(old).expect("a settings.json without obsidian_vault loads");
        assert_eq!(s.obsidian_vault, None);
        let with = Settings { obsidian_vault: Some(PathBuf::from("/Users/me/Notes Vault")), ..Default::default() };
        let json = serde_json::to_string(&with).unwrap();
        assert!(json.contains(r#""obsidian_vault":"/Users/me/Notes Vault""#), "{json}");
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.obsidian_vault, Some(PathBuf::from("/Users/me/Notes Vault")));
    }

    #[test]
    fn favorites() {
        let mut s = Settings::default();
        s.toggle_favorite("a");
        s.toggle_favorite("b");
        s.move_favorite("b", -1);
        assert_eq!(s.favorites, vec!["b", "a"]);
        s.toggle_favorite("b");
        assert_eq!(s.favorites, vec!["a"]);
    }

    #[test]
    fn classify() {
        assert_eq!(ClipEntry::classify_text("https://x.com/a"), ClipKind::Link);
        assert_eq!(ClipEntry::classify_text("#ff0000"), ClipKind::Color);
        assert_eq!(ClipEntry::classify_text("hello world"), ClipKind::Text);
    }

    #[test]
    fn settings_tolerate_missing_fields() {
        let s: Settings = serde_json::from_str("{\"compact_mode\": true}").unwrap();
        assert!(s.compact_mode);
        assert_eq!(s.launcher_hotkey, "Alt+Space");
    }

    #[test]
    fn default_hotkey_can_be_overridden_or_removed() {
        let mut s = Settings::default();
        let id = "builtin:clipboard-history";
        assert_eq!(s.hotkey(id), Some("Control+KeyV"));
        s.command_mut(id).hotkey = Some("Alt+KeyV".into());
        assert_eq!(s.hotkey(id), Some("Alt+KeyV"));
        s.command_mut(id).hotkey = Some(String::new());
        assert_eq!(s.hotkey(id), None);
        assert_eq!(s.hotkey("builtin:other"), None);
    }

    #[test]
    fn notes_settings_default_and_load_from_an_old_file() {
        let d = Settings::default();
        assert_eq!(d.notes_zoom, 1.0);
        assert!(!d.notes_escape_loses_focus && !d.notes_menu_bar_button && d.notes_format_bar);
        assert_eq!(d.notes_last, None);
        let old: Settings = serde_json::from_str(r#"{"launcher_hotkey":"Alt+Space","compact_mode":true}"#).unwrap();
        assert!(old.compact_mode);
        assert_eq!((old.notes_zoom, old.notes_last.clone()), (1.0, None));
        assert!(!old.notes_escape_loses_focus && !old.notes_menu_bar_button && old.notes_format_bar);
        let mut s = Settings { notes_zoom: 1.5, notes_escape_loses_focus: true, notes_last: Some("n1".into()), ..Settings::default() };
        s.notes_format_bar = true;
        s.notes_menu_bar_button = true;
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn notes_format_bar_defaults_on_but_an_explicit_false_stays() {
        assert!(Settings::default().notes_format_bar);
        let missing: Settings = serde_json::from_str(r#"{"notes_zoom":1.2}"#).unwrap();
        assert!(missing.notes_format_bar);
        let off: Settings = serde_json::from_str(r#"{"notes_format_bar":false}"#).unwrap();
        assert!(!off.notes_format_bar);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
        assert!(!back.notes_format_bar);
    }

    #[test]
    fn hashtags_and_issue_numbers_are_not_colors() {
        for t in ["#123", "#cafe", "#fff", "#1234", " #beef "] {
            assert_eq!(ClipEntry::classify_text(t), ClipKind::Text, "{t}");
        }
        assert_eq!(ClipEntry::classify_text("#ff0000"), ClipKind::Color);
        assert_eq!(ClipEntry::classify_text("#FF000080"), ClipKind::Color);
        assert_eq!(ClipEntry::classify_text("rgb(1, 2, 3)"), ClipKind::Color);
    }

    #[test]
    fn note_title_matches_the_display_title() {
        let mk = |text: &str| Note { id: "1".into(), text: text.into(), created: 0, modified: 0, pinned_at: None, deleted_at: None };
        assert_eq!(mk("###").title(), "Untitled");
        assert_eq!(mk("").title(), "Untitled");
        for t in ["# Hi", "- [ ] todo", "> quote", "plain **bold**"] {
            assert_eq!(mk(t).title(), crate::notes::display_title(&mk(t)), "{t}");
        }
    }

    #[test]
    fn clip_display_title_collapses_whitespace_and_caps_at_120_chars() {
        let mk = |content: String| ClipEntry {
            id: "1".into(),
            kind: ClipKind::Text,
            content,
            title: None,
            copied_at: 0,
            pinned: false,
            source_app: None,
            times_copied: 1,
            width: 0,
            height: 0,
        };
        assert_eq!(mk("  a \n\t b   c  ".into()).display_title(), "a b c");
        assert_eq!(mk("   \n ".into()).display_title(), "");
        let big = mk("word ".repeat(40_000));
        let t = big.display_title();
        assert_eq!(t.chars().count(), 120);
        assert!(t.starts_with("word word"));
        assert_eq!(mk("é ".repeat(500)).display_title().chars().count(), 120);
    }

    #[test]
    fn note_title() {
        let n = Note { id: "1".into(), text: "\n# Groceries\n- milk".into(), created: 0, modified: 0, pinned_at: None, deleted_at: None };
        assert_eq!(n.title(), "Groceries");
    }
}

/// One line of the calculator history.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CalcEntry {
    pub question: String,
    pub display: String,
    pub raw: String,
    pub value: f64,
    pub unit: Option<String>,
    pub at: i64,
}

#[cfg(test)]
mod chat_tests {
    use super::*;

    #[test]
    fn chats_upsert_by_id_newest_first_and_capped() {
        let mut v = vec![];
        upsert_chat(&mut v, Chat::new("a".into(), vec![("q1".into(), "a1".into())], 10));
        upsert_chat(&mut v, Chat::new("b".into(), vec![("q2".into(), "a2".into())], 20));
        upsert_chat(&mut v, Chat::new("a".into(), vec![("q1".into(), "a1".into()), ("q3".into(), "a3".into())], 30));
        assert_eq!(v.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(v[0].turns.len(), 2);
        assert_eq!(v[0].title, "q1");
        for i in 0..MAX_CHATS + 5 {
            upsert_chat(&mut v, Chat::new(format!("x{i}"), vec![], i as i64 + 100));
        }
        assert_eq!(v.len(), MAX_CHATS);
    }
}
