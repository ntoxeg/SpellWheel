pub mod display_settings;
pub mod editor_base;
pub mod visual_toml_parser;

use crate::debugging::run_once;
use arc_swap::ArcSwap;
use lazy_static::lazy_static;
use std::fs::{metadata, read_to_string};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use crate::paths;
use crate::settings::editor_base::{EditorBase, SaveResult};
use crate::sync::MutexExt;

macro_rules! settings {
    ($($name:ident: $t:ty),*$(,)?) => {
        pub const KEYS: &[&str] = &[
            $(stringify!($name),)*
        ];

        #[derive(Clone)]
        pub struct Settings {
            $(
                pub $name: $t,
            )*
            parsed: ParsedSettings,
        }

        impl<'de> serde::Deserialize<'de> for Settings {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                use serde::de::{MapAccess, Visitor};
                use std::fmt;

                struct SettingsVisitor;

                impl<'de> Visitor<'de> for SettingsVisitor {
                    type Value = Settings;

                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        write!(f, "a settings map")
                    }

                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Settings, A::Error> {
                        let mut this = Settings::default();

                        while let Some(key) = map.next_key::<String>()? {
                            match key.as_str() {
                                $(stringify!($name) => {
                                    this.$name = map.next_value()?;
                                })*
                                _ => { map.next_value::<serde::de::IgnoredAny>()?; }
                            }
                        }

                        this.parsed = ParsedSettings::new(&this);
                        Ok(this)
                    }
                }

                deserializer.deserialize_map(SettingsVisitor)
            }
        }

        impl Default for Settings {
            fn default() -> Self {
                let mut this = Self {
                    $(
                        $name: $name(),
                    )*
                    parsed: ParsedSettings::default(),
                };
                this.parsed = ParsedSettings::new(&this);
                this
            }
        }
    };
}

settings!(
    spell_wheel_enabled: bool,
    item_wheel_enabled: bool,
    spells_key: String,
    quick_items_key: String,
    spell_wheel_input_type: String,
    item_wheel_input_type: String,
    scrolling_toggles_wheel: bool,
    use_item_on_release: bool,
    style: String,
    highlight_time: f32,
    highlight_expansion: f32,
    controller_wheel_open_delay: f32,
    center_on_close: bool,
    switch_instantly: bool,
    slowdown_enabled: bool,
    slowdown_factor: f32,
    item_slowdown_factor: Option<f32>,
    slowdown_ease_time: f32,
    item_names: String,
    text_shadows: bool,
    icon_tint: [f32; 4],
    icon_background_tint: [f32; 4],
    name_tint: [f32; 4],
    font_scale_multiplier: f32,
    icon_scale_multiplier: f32,
    radius_multiplier: f32,
    mouse_min_radius: f32,
    controller_min_radius: f32,
    mods: Vec<String>,
    modded_spells: Vec<String>,
    await_xinput_hook: bool,
    debugging: bool,
    timing_offset: f32,
    force_rgba: bool,
);

pub fn spell_wheel_enabled() -> bool {
    true
}

pub fn item_wheel_enabled() -> bool {
    true
}

pub fn spells_key() -> String {
    "INGAME".to_string()
}

pub fn quick_items_key() -> String {
    "INGAME".to_string()
}

pub const fn center_on_close() -> bool {
    true
}

pub fn style() -> String {
    "pretty".to_string()
}

pub fn spell_wheel_input_type() -> String {
    "HOLD".to_string()
}

pub fn item_wheel_input_type() -> String {
    "HOLD".to_string()
}

pub fn scrolling_toggles_wheel() -> bool {
    false
}

pub fn use_item_on_release() -> bool {
    false
}

pub const fn highlight_time() -> f32 {
    0.15
}

pub const fn highlight_expansion() -> f32 {
    0.15
}

pub const fn controller_wheel_open_delay() -> f32 {
    0.5
}

pub const fn switch_instantly() -> bool {
    true
}

pub const fn slowdown_enabled() -> bool {
    true
}

pub const fn slowdown_factor() -> f32 {
    0.25
}

pub const fn item_slowdown_factor() -> Option<f32> {
    None
}

pub const fn slowdown_ease_time() -> f32 {
    0.15
}

pub fn item_names() -> String {
    "show".to_string()
}

pub const fn text_shadows() -> bool {
    true
}

pub const fn icon_tint() -> [f32; 4] {
    [1.0; 4]
}

pub const fn icon_background_tint() -> [f32; 4] {
    [1.0; 4]
}

pub const fn name_tint() -> [f32; 4] {
    [1.0; 4]
}

pub const fn debugging() -> bool {
    false
}

pub const fn font_scale_multiplier() -> f32 {
    1.0
}

pub const fn icon_scale_multiplier() -> f32 {
    0.15
}

pub const fn radius_multiplier() -> f32 {
    0.3
}

pub fn mods() -> Vec<String> {
    Vec::new()
}

pub fn modded_spells() -> Vec<String> {
    Vec::new()
}

pub const fn await_xinput_hook() -> bool {
    false
}

pub const fn mouse_min_radius() -> f32 {
    0.3
}

pub const fn controller_min_radius() -> f32 {
    0.9
}

pub const fn timing_offset() -> f32 {
    0.0
}

pub const fn force_rgba() -> bool {
    false
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemNames {
    #[default]
    Show,
    Center,
    Hide
}

impl<S: AsRef<str>> From<S> for ItemNames {
    fn from(value: S) -> Self {
        match value.as_ref().to_lowercase().as_str() {
            "show" => Self::Show,
            "center" => Self::Center,
            "hide" => Self::Hide,
            _ => Self::Show,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Style {
    Simple,
    #[default]
    Pretty
}

impl<S: AsRef<str>> From<S> for Style {
    fn from(value: S) -> Self {
        match value.as_ref().to_lowercase().as_str() {
            "simple" => Self::Simple,
            "pretty" => Self::Pretty,
            _ => Self::Pretty,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InputType {
    #[default]
    Hold,
    Toggle
}

impl<S: AsRef<str>> From<S> for InputType {
    fn from(value: S) -> Self {
        match value.as_ref().to_lowercase().as_str() {
            "hold" => Self::Hold,
            "toggle" => Self::Toggle,
            _ => Self::Hold,
        }
    }
}

#[derive(Clone, Default)]
pub struct SettingsContext {
    src: Arc<str>,
    settings: Arc<Settings>,
    /// Whether `src` couldn't be parsed, so `settings` are older than it
    has_error: bool,
}

lazy_static!(
    // Loaded on first access, which is in init(). After that only the hot reload thread and save() do disk IO.
    static ref SETTINGS_CACHE: ArcSwap<SettingsContext> = ArcSwap::from_pointee(
        SettingsContext::open_toml(&paths::settings(), &SettingsContext::default()).unwrap_or_default()
    );
    // Held from accessing the file until SETTINGS_CACHE is updated, so that the hot reload thread can't
    // replace what save() stored with what it read before that
    static ref SETTINGS_FILE: Mutex<()> = Mutex::new(());
);

impl SettingsContext {
    /// Reads the settings at `path`. If they can't be parsed, `src` still tracks the file
    /// while the settings stay as they were in `prev`.
    fn open_toml(path: &Path, prev: &Self) -> io::Result<Self> {
        Ok(Self::parse_toml(&read_to_string(path)?, prev))
    }

    fn parse_toml(src: &str, prev: &Self) -> Self {
        let (settings, has_error) = match toml::from_str(src) {
            Ok(settings) => (Arc::new(settings), false),
            Err(err) => {
                tracing::error!("Could not parse settings TOML, keeping the last valid settings (or the defaults): {err}");
                (prev.settings.clone(), true)
            }
        };
        Self {
            src: src.into(),
            settings,
            has_error,
        }
    }

    pub fn read_or_default() -> Arc<Self> {
        SETTINGS_CACHE.load_full()
    }

    /// Saves the text of the settings editor, see [EditorBase::save]. Text with errors is saved too, so that
    /// no work gets lost.
    pub fn save(text: &str, base: &mut EditorBase) -> SaveResult {
        let _guard = SETTINGS_FILE.lock_or_recover();
        let result = match base.save(&paths::settings(), text, Instant::now()) {
            Ok(true) => {
                let ctx = Self::parse_toml(text, &Self::read_or_default());
                let has_error = ctx.has_error;
                SETTINGS_CACHE.store(Arc::new(ctx));
                if has_error { SaveResult::SavedWithError } else { SaveResult::Saved }
            }
            Ok(false) => SaveResult::Conflict,
            Err(err) => SaveResult::Failed(err),
        };
        match result {
            SaveResult::Saved => tracing::info!("{result}"),
            SaveResult::SavedWithError | SaveResult::Conflict => tracing::warn!("{result}"),
            SaveResult::Failed(_) => tracing::error!("{result}"),
        }
        result
    }

    fn reload_if_changed(watcher: &mut SettingsWatcher) {
        let _guard = SETTINGS_FILE.lock_or_recover();
        if let Some(ctx) = watcher.poll(&Self::read_or_default()) {
            SETTINGS_CACHE.store(Arc::new(ctx));
        }
    }
}

struct SettingsWatcher {
    path: PathBuf,
    /// Modification time and length of the file when it was last loaded.
    seen: Option<(SystemTime, u64)>,
    last_error: Option<io::ErrorKind>,
}

impl SettingsWatcher {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            seen: None,
            last_error: None,
        }
    }

    /// Returns the new settings if the file changed since the last successful load.
    fn poll(&mut self, prev: &SettingsContext) -> Option<SettingsContext> {
        match self.try_poll(prev) {
            Ok(ctx) => {
                self.last_error = None;
                ctx
            }
            Err(err) => {
                // This is retried on every poll, so only log when the error changes
                if self.last_error.replace(err.kind()) != Some(err.kind()) {
                    tracing::error!("Could not read settings in {:?}, keeping the last valid settings (or the defaults): {err}", self.path);
                }
                None
            }
        }
    }

    fn try_poll(&mut self, prev: &SettingsContext) -> io::Result<Option<SettingsContext>> {
        // Has to come before the read, so that a write during the read is picked up by the next poll
        let metadata = metadata(&self.path)?;
        let current = (metadata.modified()?, metadata.len());
        if self.seen == Some(current) {
            return Ok(None);
        }
        let ctx = SettingsContext::open_toml(&self.path, prev)?;
        self.seen = Some(current);
        Ok(Some(ctx))
    }
}

/// Reloads the settings in the background whenever the file changes. The first poll always loads,
/// so errors from before the log file existed are logged too.
pub fn start_hot_reload() {
    let mut watcher = SettingsWatcher::new(paths::settings());
    let spawned = std::thread::Builder::new()
        .name("spellwheel-settings".to_string())
        .spawn(move || loop {
            SettingsContext::reload_if_changed(&mut watcher);
            std::thread::sleep(Duration::from_secs(1));
        });
    if let Err(err) = spawned {
        tracing::error!("Could not start settings hot reload: {err}");
    }
}

/// Settings strings parsed once per load, since input hooks check these on every call.
#[derive(Clone, Copy, Default)]
struct ParsedSettings {
    spells_key_ingame: bool,
    quick_items_key_ingame: bool,
    spell_wheel_input_type: InputType,
    item_wheel_input_type: InputType,
    style: Style,
    item_names: ItemNames,
}

impl ParsedSettings {
    fn new(settings: &Settings) -> Self {
        Self {
            spells_key_ingame: settings.spells_key.eq_ignore_ascii_case("ingame"),
            quick_items_key_ingame: settings.quick_items_key.eq_ignore_ascii_case("ingame"),
            spell_wheel_input_type: settings.spell_wheel_input_type.as_str().into(),
            item_wheel_input_type: settings.item_wheel_input_type.as_str().into(),
            style: settings.style.as_str().into(),
            item_names: settings.item_names.as_str().into(),
        }
    }
}

impl Settings {
    pub fn read_or_default() -> Arc<Self> {
        SETTINGS_CACHE.load().settings.clone()
    }

    pub fn mods(&self) -> &[String] {
        match (self.mods.is_empty(), self.modded_spells.is_empty()) {
            (true, true) => &[],
            (true, false) => &self.modded_spells,
            (false, true) => &self.mods,
            (false, false) => {
                run_once!("Settings::mods" => {
                    tracing::warn!(
                        "Both 'mods' and 'modded_spells' aren't empty. Defaulting to 'mods'.\n\
                        'modded_spells' is old and 'mods' should be used instead"
                    );
                });
                &self.mods
            }
        }
    }

    pub fn item_names(&self) -> ItemNames {
        self.parsed.item_names
    }

    pub fn style(&self) -> Style {
        self.parsed.style
    }

    pub fn spells_key_ingame(&self) -> bool {
        self.parsed.spells_key_ingame
    }

    pub fn quick_items_key_ingame(&self) -> bool {
        self.parsed.quick_items_key_ingame
    }

    pub fn spell_wheel_input_type(&self) -> InputType {
        self.parsed.spell_wheel_input_type
    }

    pub fn item_wheel_input_type(&self) -> InputType {
        self.parsed.item_wheel_input_type
    }
    
    // Returns the highlight time t normalized. Takes into account self.highlight_time = 0.
    pub fn normalized_highlight_time(&self, t: f32) -> f32 {
        if self.highlight_time == 0.0 {
            if t > 0.0 {
                1.0
            } else {
                0.0
            }
        } else {
            t / self.highlight_time
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{remove_file, write, File};

    fn parse(src: &str) -> Settings {
        toml::from_str(src).unwrap()
    }

    pub struct TempToml(pub PathBuf);

    impl TempToml {
        pub fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("spellwheel-{}-{name}.toml", std::process::id())))
        }
    }

    impl Drop for TempToml {
        fn drop(&mut self) {
            let _ = remove_file(&self.0);
        }
    }

    #[test]
    fn defaults_are_parsed() {
        let settings = Settings::default();
        assert!(settings.spells_key_ingame());
        assert!(settings.quick_items_key_ingame());
        assert_eq!(settings.spell_wheel_input_type(), InputType::Hold);
        assert_eq!(settings.item_wheel_input_type(), InputType::Hold);
        assert_eq!(settings.style(), Style::Pretty);
        assert_eq!(settings.item_names(), ItemNames::Show);
    }

    #[test]
    fn deserialized_strings_are_parsed_case_insensitively() {
        let settings = parse(r#"
            spells_key = "InGame"
            quick_items_key = "TAB"
            spell_wheel_input_type = "ToGGle"
            item_wheel_input_type = "nonsense"
            style = "SIMPLE"
            item_names = "Center"
        "#);
        assert!(settings.spells_key_ingame());
        assert!(!settings.quick_items_key_ingame());
        assert_eq!(settings.spell_wheel_input_type(), InputType::Toggle);
        assert_eq!(settings.item_wheel_input_type(), InputType::Hold);
        assert_eq!(settings.style(), Style::Simple);
        assert_eq!(settings.item_names(), ItemNames::Center);
    }

    fn slowdown(settings: &Settings) -> (bool, f32, Option<f32>, f32) {
        (
            settings.slowdown_enabled, settings.slowdown_factor,
            settings.item_slowdown_factor, settings.slowdown_ease_time,
        )
    }

    #[test]
    fn slowdown_settings() {
        assert_eq!(slowdown(&parse("")), (true, 0.25, None, 0.15));
        assert_eq!(slowdown(&parse("
            slowdown_enabled = false
            slowdown_factor = 0.1
            item_slowdown_factor = 0.5
            slowdown_ease_time = 0.0
        ")), (false, 0.1, Some(0.5), 0.0));
    }

    #[test]
    fn shipped_toml_matches_slowdown_defaults() {
        let src = include_str!("../../build/spellwheel.toml");
        assert_eq!(slowdown(&parse(src)), slowdown(&Settings::default()));
        // item_slowdown_factor isn't set by default, so there's only an example
        for key in ["slowdown_enabled", "slowdown_factor", "# item_slowdown_factor", "slowdown_ease_time"] {
            let is_present = src.lines().any(|line| line.split_once(" = ").is_some_and(|(name, _)| name == key));
            assert!(is_present, "{key} is missing");
        }
    }

    #[test]
    fn parse_error_keeps_last_valid_settings() {
        let file = TempToml::new("parse-error");
        let mut watcher = SettingsWatcher::new(file.0.clone());

        write(&file.0, "slowdown_factor = 0.5").unwrap();
        let valid = watcher.poll(&SettingsContext::default()).unwrap();
        assert_eq!(valid.settings.slowdown_factor, 0.5);
        assert!(!valid.has_error);

        write(&file.0, "slowdown_factor = ").unwrap();
        let invalid = watcher.poll(&valid).unwrap();
        assert_eq!(invalid.settings.slowdown_factor, 0.5);
        assert_eq!(&*invalid.src, "slowdown_factor = ");
        assert!(invalid.has_error);
    }

    #[test]
    fn only_reloads_when_the_file_changes() {
        let file = TempToml::new("changes");
        let mut watcher = SettingsWatcher::new(file.0.clone());
        let prev = SettingsContext::default();

        write(&file.0, "slowdown_factor = 0.5").unwrap();
        assert!(watcher.poll(&prev).is_some());
        assert!(watcher.poll(&prev).is_none());

        // Same length, so this only differs by modification time
        write(&file.0, "slowdown_factor = 0.6").unwrap();
        File::options().write(true).open(&file.0).unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(5)).unwrap();
        assert_eq!(watcher.poll(&prev).unwrap().settings.slowdown_factor, 0.6);
        assert!(watcher.poll(&prev).is_none());
    }

    #[test]
    fn read_errors_are_retried() {
        let file = TempToml::new("read-error");
        let mut watcher = SettingsWatcher::new(file.0.clone());
        let prev = SettingsContext::default();

        assert!(watcher.poll(&prev).is_none());
        assert_eq!(watcher.last_error, Some(io::ErrorKind::NotFound));

        // Exists, but isn't readable as text. Must not count as seen
        write(&file.0, [0xFF, 0xFE]).unwrap();
        assert!(watcher.poll(&prev).is_none());
        assert_eq!(watcher.seen, None);
        assert_eq!(watcher.last_error, Some(io::ErrorKind::InvalidData));

        write(&file.0, "slowdown_factor = 0.5").unwrap();
        assert_eq!(watcher.poll(&prev).unwrap().settings.slowdown_factor, 0.5);
        assert_eq!(watcher.last_error, None);
    }
}
