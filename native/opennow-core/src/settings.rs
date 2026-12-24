use crate::proxy::normalize_proxy_url;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const NATIVE_TRANSPORT: &str = "nvst";
const CONSOLE_POLICY_VERSION: &str = "qtConsoleModePolicyVersion";
const STEAM_DECK_IDENTITY_POLICY: &str = "steamDeckIdentityDefaultApplied";
const DMI_DIRECTORY: &str = "/sys/devices/virtual/dmi/id";
const WINDOWS_GPU_DEVICE_ID: &str = "windowsGpuDeviceId";
const MAXIMUM_WINDOWS_GPU_DEVICE_ID_BYTES: usize = 1024;
const MAXIMUM_BOOTSTRAP_SETTINGS_BYTES: u64 = 1024 * 1024;
const MAXIMUM_SHORTCUT_BYTES: usize = 80;
const SHORTCUT_KEYS: [&str; 10] = [
    "shortcutToggleStats",
    "shortcutTogglePointerLock",
    "shortcutToggleFullscreen",
    "shortcutStopStream",
    "shortcutToggleAntiAfk",
    "shortcutToggleMicrophone",
    "shortcutScreenshot",
    "shortcutToggleRecording",
    "shortcutSaveClip",
    "shortcutToggleFrameGeneration",
];
const RESERVED_SHORTCUTS: [&str; 2] = ["Ctrl+G", "Shift+F3"];
const HDR_NOTICE_SHOWN: &str = "hdrNoticeShownGameIds";
const MAXIMUM_HDR_NOTICE_SHOWN: usize = 200;
const MAXIMUM_CONTROLLER_PROFILES: usize = 32;
const MAXIMUM_CONTROLLER_PROFILE_KEY_CHARS: usize = 160;
const MAXIMUM_CONTROLLER_PROFILE_NAME_CHARS: usize = 80;
const MAXIMUM_CONTROLLER_PROFILE_MAPPING_CHARS: usize = 40;
/// A profile's per-game Steam Input layout choices, keyed by the game's trimmed, lowercased title.
const MAXIMUM_CONTROLLER_GAME_LAYOUTS: usize = 64;
const MAXIMUM_CONTROLLER_GAME_KEY_CHARS: usize = 120;
/// Per-game stream overrides, keyed by the session's `catalogAppId`. Each entry holds only the
/// fields the player changed for that game; every other stream setting comes from the globals.
pub const GAME_STREAM_OVERRIDES: &str = "gameStreamOverrides";
const GAME_STREAM_OVERRIDE_FIELDS: [&str; 3] = ["resolution", "fps", "maxBitrateMbps"];
const MAXIMUM_GAME_STREAM_OVERRIDES: usize = 1000;
const MAXIMUM_GAME_STREAM_OVERRIDE_KEY_CHARS: usize = 128;
/// The player's scaling of imported Steam Input layouts: percentages, then the flick-stick turn.
const STEAM_INPUT_TUNING: [(&str, i64, i64, i64); 5] = [
    ("steamInputTrackpadMouse", 10, 500, 100),
    ("steamInputStickMouse", 10, 500, 100),
    ("steamInputGyro", 10, 500, 100),
    ("steamInputScroll", 10, 500, 100),
    ("steamInputFlickTurn", 500, 20_000, 4_000),
];
const CONTROLLER_PROFILE_TUNING: [(&str, i64); 6] = [
    ("leftStickDeadzone", 50),
    ("rightStickDeadzone", 50),
    ("vibrationIntensity", 100),
    ("gyroSensitivity", 500),
    ("leftPadSensitivity", 500),
    ("rightPadSensitivity", 500),
];
/// What a controller's back paddles, extra buttons, gyro and trackpads do in a stream. The shell
/// owns the vocabulary of these values; the store only keeps them short and plain.
const CONTROLLER_PROFILE_MAPPING: [&str; 12] = [
    "bindPaddle1",
    "bindPaddle2",
    "bindPaddle3",
    "bindPaddle4",
    "bindMisc1",
    "bindTouchpad",
    "bindMisc2",
    "gyroMode",
    "gyroActivation",
    "leftPadMode",
    "rightPadMode",
    "layout",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoadPolicy {
    ReadWrite,
    ReadOnly,
}

pub struct SettingsStore {
    path: PathBuf,
    values: Map<String, Value>,
    // Preserve fields owned by an older/newer Electron build so trying the Qt
    // client and then rolling back never destroys settings it does not know.
    // Unknown values are not exposed over the shell/core contract.
    passthrough: Map<String, Value>,
}

impl SettingsStore {
    pub fn load(data_dir: Option<PathBuf>) -> io::Result<Self> {
        Self::load_with_policy(data_dir, LoadPolicy::ReadWrite)
    }

    pub(super) fn windows_gpu_device_id_read_only(data_dir: Option<PathBuf>) -> io::Result<String> {
        let store = Self::load_with_policy(data_dir, LoadPolicy::ReadOnly)?;
        Ok(store.values[WINDOWS_GPU_DEVICE_ID]
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    fn load_with_policy(data_dir: Option<PathBuf>, policy: LoadPolicy) -> io::Result<Self> {
        let path = data_dir
            .unwrap_or_else(default_data_dir)
            .join("settings.json");
        if policy == LoadPolicy::ReadWrite {
            tighten_settings_files(&path)?;
        }
        let defaults = defaults();
        let mut values = defaults.clone();
        let mut passthrough = Map::new();
        let mut migrate_onboarding = false;
        let mut recovered_backup = false;
        let backup = path.with_extension("json.bak");
        if path.exists() || backup.exists() {
            let persisted = read_persisted_settings(&path, policy).or_else(|| {
                let persisted = read_persisted_settings(&backup, policy);
                recovered_backup = persisted.is_some();
                persisted
            });
            match persisted {
                Some(persisted) => {
                    if !persisted.contains_key("webrtcCompatibilityMode")
                        && persisted.get("allianceWebrtcCompatibility") == Some(&json!(true))
                    {
                        values.insert("webrtcCompatibilityMode".to_owned(), json!("on"));
                    }
                    if !persisted.contains_key("startAsLastUsedAccount")
                        && persisted.get("consoleProfilePickerOnLaunch") == Some(&json!(false))
                    {
                        values.insert("startAsLastUsedAccount".to_owned(), json!(true));
                    }
                    migrate_onboarding = policy == LoadPolicy::ReadWrite
                        && !persisted.contains_key("onboardingCompleted");
                    if migrate_onboarding {
                        values.insert("onboardingCompleted".to_owned(), json!(true));
                    }
                    for (key, value) in persisted {
                        if defaults.contains_key(&key) {
                            let value = if key == "gameCollections" {
                                match normalize_game_collections(value) {
                                    Ok(value) => value,
                                    Err(_) if policy == LoadPolicy::ReadOnly => {
                                        defaults["gameCollections"].clone()
                                    }
                                    Err(error) => {
                                        return Err(io::Error::new(
                                            io::ErrorKind::InvalidData,
                                            error,
                                        ));
                                    }
                                }
                            } else if policy == LoadPolicy::ReadWrite && key == "mouseAcceleration"
                            {
                                value.as_bool().map_or(value.clone(), |enabled| {
                                    Value::Number((if enabled { 100 } else { 1 }).into())
                                })
                            } else {
                                value
                            };
                            values.insert(key, value);
                        } else if !matches!(key.as_str(), "nativeHdrSupported" | "nativeHdrDisplay")
                        {
                            if policy == LoadPolicy::ReadWrite
                                && key == "sessionTimeRemainingDisplay"
                                && matches!(value.as_str(), Some("stats" | "both"))
                            {
                                values.insert(
                                    "showSessionTimeRemainingInStatsOverlay".to_owned(),
                                    Value::Bool(true),
                                );
                            }
                            passthrough.insert(key, value);
                        }
                    }
                }
                None => {
                    if policy == LoadPolicy::ReadWrite {
                        let corrupt_path = path.with_extension("json.corrupt");
                        let _ = fs::rename(&path, corrupt_path);
                    }
                }
            }
        }
        let mut store = Self {
            path,
            values,
            passthrough,
        };
        if policy == LoadPolicy::ReadWrite {
            store.migrate_native_fullscreen_shortcut();
        }
        // Old builds enabled automatic switching by default, so an existing
        // true value is not reliable evidence of opt-in. Reset that policy once;
        // subsequent explicit opt-ins survive every restart.
        let migrate_console_policy = policy == LoadPolicy::ReadWrite
            && store.passthrough.get(CONSOLE_POLICY_VERSION) != Some(&json!(1));
        if migrate_console_policy {
            store
                .values
                .insert("switchToConsoleOnPad".to_owned(), json!(false));
            store
                .passthrough
                .insert(CONSOLE_POLICY_VERSION.to_owned(), json!(1));
        }
        let steam_deck_identity_applied = policy == LoadPolicy::ReadWrite
            && store.apply_steam_deck_identity_default(on_steam_deck());
        let codec_before_normalize = store.values["codec"].clone();
        let fallback_before_normalize = store.values["fallbackCodec"].clone();
        store.normalize();
        // Persist a first-launch codec/color heal: profiles saved before the
        // settings page greyed out unsupported combinations are repaired toward
        // Auto above; write the repaired values back so the fix sticks.
        let codec_color_healed = policy == LoadPolicy::ReadWrite
            && (store.values["codec"] != codec_before_normalize
                || store.values["fallbackCodec"] != fallback_before_normalize);
        if policy == LoadPolicy::ReadWrite
            && (recovered_backup
                || ((migrate_console_policy
                    || migrate_onboarding
                    || codec_color_healed
                    || steam_deck_identity_applied)
                    && store.path.exists()))
        {
            store.save()?;
        }
        Ok(store)
    }

    pub fn all(&self) -> Value {
        Value::Object(self.values.clone())
    }

    pub fn set(&mut self, key: &str, mut value: Value) -> Result<Value, String> {
        if matches!(key, "providerRegions" | "regionProviderIdpId") {
            return Err("Provider region metadata is managed with the selected region".into());
        }
        if !defaults().contains_key(key) {
            return Err(format!("Unknown setting: {key}"));
        }
        if matches!(key, "codec" | "fallbackCodec") {
            // Reject only recognized explicit codecs that the saved color mode
            // cannot use. Unknown spellings fall through to normalize_choice,
            // which clamps them to Auto.
            if let Some(codec) = value.as_str() {
                let name = codec.trim().to_ascii_lowercase();
                let known_explicit =
                    matches!(name.as_str(), "h264" | "avc" | "h265" | "hevc" | "av1");
                if known_explicit {
                    let color = self.values["colorQuality"].as_str().unwrap_or("8bit_420");
                    if !crate::streamer::codec_supports_color_quality(&name, color) {
                        return Err(format!(
                            "{codec} cannot request {color}. Select Auto or H.265 for advanced color."
                        ));
                    }
                }
            }
        }
        if matches!(key, "gameLanguage" | "keyboardLayout") {
            crate::language::validate_setting(key, &value)?;
        }
        if key == "audioOutputDevice" {
            validate_bounded_string(&value, key, 1024)?;
        }
        if key == WINDOWS_GPU_DEVICE_ID {
            validate_bounded_string(&value, key, MAXIMUM_WINDOWS_GPU_DEVICE_ID_BYTES)?;
        }
        if key == "gameCollections" {
            value = normalize_game_collections(value)?;
        }
        if key == "sessionProxyUrl" {
            let raw = value
                .as_str()
                .ok_or_else(|| "sessionProxyUrl must be a string".to_owned())?
                .trim();
            value = if raw.is_empty() {
                Value::String(String::new())
            } else {
                Value::String(normalize_proxy_url(raw)?.normalized_url)
            };
        }
        if key == "sessionProxyEnabled" && value.as_bool() == Some(true) {
            let raw = self.values["sessionProxyUrl"].as_str().unwrap_or("");
            normalize_proxy_url(raw)?;
        }
        let previous_values = self.values.clone();
        if key == "allianceWebrtcCompatibility" {
            self.values.insert(
                "webrtcCompatibilityMode".to_owned(),
                json!(if value == true { "on" } else { "off" }),
            );
        }
        self.values.insert(key.to_owned(), value);
        self.normalize();
        if key == "microphoneMode" && self.values.get(key) == Some(&json!("voice-activity")) {
            self.values
                .insert("microphoneDeviceId".to_owned(), json!(""));
        }
        if key == "themePack" {
            let light = matches!(self.values[key].as_str(), Some("bone" | "cobalt"));
            self.values.insert(
                "appTheme".to_owned(),
                json!(if light { "light" } else { "dark" }),
            );
            self.values
                .insert("themeAccentOverride".to_owned(), json!(false));
        } else if key == "appAccentColor" {
            self.values
                .insert("themeAccentOverride".to_owned(), json!(true));
        }
        if key == "launchInConsoleMode" && self.values.get(key) == Some(&json!(false)) {
            self.values
                .insert("switchToConsoleOnPad".to_owned(), json!(false));
        }
        if let Err(error) = self.save() {
            self.values = previous_values;
            return Err(format!("Could not save settings: {error}"));
        }
        Ok(self.values.get(key).cloned().unwrap_or(Value::Null))
    }

    #[cfg(test)]
    pub fn reset(&mut self) -> Result<Value, String> {
        self.reset_with(false)
    }

    /// Restores the defaults. `keep_game_stream_overrides` resets only the global settings and
    /// leaves every game's stream overrides in place.
    pub fn reset_with(&mut self, keep_game_stream_overrides: bool) -> Result<Value, String> {
        let previous_values = self.values.clone();
        self.values = defaults();
        self.values.insert(
            "onboardingCompleted".to_owned(),
            previous_values["onboardingCompleted"].clone(),
        );
        if keep_game_stream_overrides {
            self.values.insert(
                GAME_STREAM_OVERRIDES.to_owned(),
                previous_values[GAME_STREAM_OVERRIDES].clone(),
            );
        }
        self.normalize();
        if let Err(error) = self.save() {
            self.values = previous_values;
            return Err(format!("Could not reset settings: {error}"));
        }
        Ok(self.all())
    }

    pub fn set_shortcuts(&mut self, bindings: &Value) -> Result<Map<String, Value>, String> {
        let bindings = bindings
            .as_object()
            .filter(|bindings| !bindings.is_empty())
            .ok_or_else(|| "Shortcut bindings must be a non-empty object".to_owned())?;
        let mut applied = Map::new();
        for (key, value) in bindings {
            if !SHORTCUT_KEYS.contains(&key.as_str()) {
                return Err(format!("Unknown shortcut setting: {key}"));
            }
            let chord = value
                .as_str()
                .ok_or_else(|| format!("{key} must be a string"))?
                .trim();
            if chord.len() > MAXIMUM_SHORTCUT_BYTES {
                return Err(format!("{key} is too long"));
            }
            if RESERVED_SHORTCUTS
                .iter()
                .any(|reserved| canonical_shortcut(reserved) == canonical_shortcut(chord))
            {
                return Err(format!("{chord} is reserved"));
            }
            applied.insert(key.clone(), Value::String(chord.to_owned()));
        }
        let chord_of = |key: &str| {
            applied
                .get(key)
                .or_else(|| self.values.get(key))
                .and_then(Value::as_str)
                .map(canonical_shortcut)
                .unwrap_or_default()
        };
        for changed in applied.keys() {
            let chord = chord_of(changed);
            if chord.is_empty() {
                continue;
            }
            if let Some(owner) = SHORTCUT_KEYS
                .iter()
                .find(|key| **key != changed.as_str() && chord_of(key) == chord)
            {
                return Err(format!(
                    "{} is assigned to both {changed} and {owner}",
                    applied[changed].as_str().unwrap_or_default()
                ));
            }
        }
        let previous_values = self.values.clone();
        for (key, value) in &applied {
            self.values.insert(key.clone(), value.clone());
        }
        self.normalize();
        if let Err(error) = self.save() {
            self.values = previous_values;
            return Err(format!("Could not save settings: {error}"));
        }
        Ok(applied
            .keys()
            .map(|key| (key.clone(), self.values[key].clone()))
            .collect())
    }

    pub fn set_provider_region(&mut self, provider: &str, value: Value) -> Result<Value, String> {
        validate_bounded_string(&value, "region", 256)?;
        if provider.is_empty() || provider.len() > 256 {
            return Err("Invalid region provider".into());
        }
        let previous_values = self.values.clone();
        let mut regions = self.values["providerRegions"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        if !regions.contains_key(provider) && regions.len() >= 32 {
            return Err("Too many saved region providers".into());
        }
        regions.insert(provider.to_owned(), value.clone());
        self.values
            .insert("providerRegions".into(), Value::Object(regions));
        self.values
            .insert("regionProviderIdpId".into(), json!(provider));
        self.values.insert("region".into(), value.clone());
        if let Err(error) = self.save() {
            self.values = previous_values;
            return Err(format!("Could not save region: {error}"));
        }
        Ok(value)
    }

    fn normalize(&mut self) {
        normalize_types(&mut self.values);
        normalize_recent_ids(&mut self.values, HDR_NOTICE_SHOWN, MAXIMUM_HDR_NOTICE_SHOWN);
        if self.values["audioOutputDevice"]
            .as_str()
            .is_some_and(|device| device.len() > 1024 || device.contains('\0'))
        {
            self.values
                .insert("audioOutputDevice".to_owned(), json!(""));
        }
        if self.values[WINDOWS_GPU_DEVICE_ID]
            .as_str()
            .is_some_and(|device| {
                device.len() > MAXIMUM_WINDOWS_GPU_DEVICE_ID_BYTES || device.contains('\0')
            })
        {
            self.values
                .insert(WINDOWS_GPU_DEVICE_ID.to_owned(), json!(""));
        }
        normalize_resolution(&mut self.values);
        normalize_choice(
            &mut self.values,
            "desktopBackground",
            &["art", "gradient", "solid", "custom"],
            "art",
        );
        clamp_integer(&mut self.values, "desktopBackgroundOpacity", 0, 100, 30);
        let background_image = self.values["desktopBackgroundImage"].as_str().unwrap_or("");
        if !background_image.is_empty()
            && (background_image.len() > 8192
                || !url::Url::parse(background_image).is_ok_and(|url| {
                    url.scheme() == "file"
                        && url.to_file_path().is_ok()
                        && url.query().is_none()
                        && url.fragment().is_none()
                }))
        {
            self.values
                .insert("desktopBackgroundImage".to_owned(), json!(""));
        }
        normalize_choice(
            &mut self.values,
            "aspectRatio",
            &["16:9", "16:10", "21:9", "32:9", "4:3"],
            "16:9",
        );
        normalize_choice(
            &mut self.values,
            "recordingResolution",
            &["720p", "1080p", "1440p"],
            "720p",
        );
        normalize_choice(&mut self.values, "streamClientMode", &["native"], "native");
        normalize_choice(
            &mut self.values,
            "nativeVideoBackend",
            &[
                "auto",
                "d3d11",
                "d3d12",
                "nvdec",
                "cuda",
                "vaapi",
                "v4l2",
                "vulkan",
                "videotoolbox",
                "software",
            ],
            "auto",
        );
        for key in ["nativeCloudGsyncMode", "nativeD3dFullscreenMode"] {
            normalize_choice(
                &mut self.values,
                key,
                &["auto", "disabled", "forced"],
                "auto",
            );
        }
        self.values.insert(
            "transportMode".to_owned(),
            Value::String(NATIVE_TRANSPORT.to_owned()),
        );
        normalize_choice(
            &mut self.values,
            "webrtcCompatibilityMode",
            &["auto", "on", "off"],
            "auto",
        );
        self.values.insert(
            "allianceWebrtcCompatibility".to_owned(),
            json!(self.values["webrtcCompatibilityMode"] == "on"),
        );
        normalize_choice(
            &mut self.values,
            "codec",
            &["auto", "av1", "h264", "h265"],
            "auto",
        );
        normalize_choice(
            &mut self.values,
            "fallbackCodec",
            &["auto", "h264", "h265"],
            "auto",
        );
        normalize_choice(
            &mut self.values,
            "colorQuality",
            &["8bit_420", "10bit_420", "8bit_444", "10bit_444"],
            "8bit_420",
        );
        // Keep an explicitly saved codec compatible with the saved color mode,
        // mirroring the official settings gating (H.264 is 8-bit 4:2:0 only, AV1
        // is 4:2:0 only). Repairing toward Auto preserves the saved quality
        // choice. This heals older profiles on load and re-heals after an
        // explicit color change; settings.set rejects newly incompatible
        // explicit codec selections outright.
        let color = self.values["colorQuality"]
            .as_str()
            .unwrap_or("8bit_420")
            .to_owned();
        for key in ["codec", "fallbackCodec"] {
            let codec = self.values[key].as_str().unwrap_or("auto");
            if !crate::streamer::codec_supports_color_quality(codec, &color) {
                self.values.insert(key.to_owned(), json!("auto"));
            }
        }
        normalize_choice(
            &mut self.values,
            "frameGeneration",
            &["off", "2x", "3x", "4x"],
            "off",
        );
        normalize_frame_generation_profiles(&mut self.values);
        // How the output rate is chosen. Profiles saved before the mode existed carry only
        // the level, so a saved level means multiplier mode.
        normalize_choice(
            &mut self.values,
            "frameGenerationMode",
            &["off", "multiplier", "target", "display"],
            "off",
        );
        if self.values["frameGenerationMode"] == json!("off")
            && self.values["frameGeneration"] != json!("off")
        {
            self.values
                .insert("frameGenerationMode".to_owned(), json!("multiplier"));
        }
        // 0 = follow the level; otherwise the requested displayed frame rate.
        clamp_integer(&mut self.values, "frameGenerationTargetFps", 0, 1000, 0);
        // 0 = detect from the display OpenNOW is on; otherwise a manual refresh override.
        clamp_integer(&mut self.values, "frameGenerationDisplayHz", 0, 1000, 0);
        let dlss_overrides = crate::dlss::normalize(&self.values[crate::dlss::SETTING]);
        self.values
            .insert(crate::dlss::SETTING.to_owned(), dlss_overrides);
        normalize_choice(
            &mut self.values,
            "upscaling",
            &["off", "metalfx", "fsr1"],
            "off",
        );
        clamp_integer(&mut self.values, "upscalingSharpness", 0, 15, 10);
        clamp_integer(&mut self.values, "upscalingDenoise", 0, 20, 0);
        for key in ["decoderPreference", "encoderPreference"] {
            normalize_choice(
                &mut self.values,
                key,
                &["auto", "hardware", "software"],
                "auto",
            );
        }
        normalize_choice(
            &mut self.values,
            "automaticBugReports",
            &["unset", "enabled", "disabled"],
            "unset",
        );
        if self.values["errorReportingConsent"] == "denied"
            && self.values["automaticBugReports"] == "unset"
        {
            self.values
                .insert("automaticBugReports".to_owned(), json!("disabled"));
        }
        normalize_choice(
            &mut self.values,
            "microphoneMode",
            &["disabled", "voice-activity"],
            "disabled",
        );
        normalize_choice(
            &mut self.values,
            "statsOverlayPosition",
            &["bottom-left", "bottom-right", "top-left", "top-right"],
            "bottom-left",
        );
        normalize_choice(
            &mut self.values,
            "appTheme",
            &["light", "dark", "auto"],
            "auto",
        );
        normalize_choice(
            &mut self.values,
            "appLanguage",
            &[
                "system", "de", "en", "es", "fr", "ja", "ko", "nl", "pl", "ro", "ru", "tr", "zh",
            ],
            "system",
        );
        normalize_choice(
            &mut self.values,
            "themePack",
            &[
                "default", "nocturne", "aurora", "kraft", "phosphor", "bone", "cobalt", "hibiscus",
                "chapel",
            ],
            "nocturne",
        );
        normalize_choice(
            &mut self.values,
            "appAccentColor",
            &["green", "blue", "violet", "amber", "rose", "coral", "white"],
            "green",
        );
        normalize_choice(
            &mut self.values,
            "updateChannel",
            &["stable", "nightly"],
            crate::version::update_channel(crate::version::APPLICATION_VERSION),
        );
        clamp_integer(&mut self.values, "mouseAcceleration", 1, 150, 1);
        clamp_integer(&mut self.values, "controllerLeftStickDeadzone", 0, 50, 5);
        clamp_integer(&mut self.values, "controllerRightStickDeadzone", 0, 50, 5);
        clamp_integer(
            &mut self.values,
            "controllerVibrationIntensity",
            0,
            100,
            100,
        );
        for (key, minimum, maximum, fallback) in STEAM_INPUT_TUNING {
            clamp_integer(&mut self.values, key, minimum, maximum, fallback);
        }
        clamp_integer(&mut self.values, "fps", 30, 360, 60);
        clamp_bitrate_mbps(&mut self.values);
        clamp_integer(&mut self.values, "windowWidth", 960, 7680, 1400);
        clamp_integer(&mut self.values, "windowHeight", 540, 4320, 900);
        clamp_integer(&mut self.values, "recordingFps", 30, 60, 30);
        clamp_integer(&mut self.values, "replayBufferSeconds", 15, 120, 30);
        clamp_integer(&mut self.values, "replayBufferMemoryMiB", 64, 512, 256);
        clamp_integer(&mut self.values, "antiAfkReminderEveryMinutes", 1, 120, 15);
        clamp_integer(&mut self.values, "antiAfkReminderDurationSeconds", 1, 60, 5);
        clamp_integer(&mut self.values, "sessionClockShowEveryMinutes", 1, 240, 60);
        clamp_integer(
            &mut self.values,
            "sessionClockShowDurationSeconds",
            1,
            120,
            30,
        );
        clamp_number(&mut self.values, "posterSizeScale", 0.75, 1.5, 1.05);
        clamp_number(&mut self.values, "mouseSensitivity", 0.1, 3.0, 1.0);
        clamp_number(&mut self.values, "desktopUiScale", 0.85, 1.25, 1.0);
        clamp_number(&mut self.values, "statsOverlayScale", 0.85, 1.5, 1.0);
        clamp_number(&mut self.values, "statsOverlayOpacity", 40.0, 100.0, 85.0);
        normalize_optional_integer(&mut self.values, "recordingBitrateMbps", 1, 12);
        normalize_optional_integer(&mut self.values, "windowX", -32768, 32767);
        normalize_optional_integer(&mut self.values, "windowY", -32768, 32767);
        normalize_bounded_strings(&mut self.values);
        normalize_nested_settings(&mut self.values);
    }

    fn migrate_native_fullscreen_shortcut(&mut self) {
        let fullscreen = self
            .values
            .get("shortcutToggleFullscreen")
            .and_then(Value::as_str);
        let screenshot = self
            .values
            .get("shortcutScreenshot")
            .and_then(Value::as_str);
        if fullscreen == Some("F10") && screenshot == Some("F11") {
            self.values.insert(
                "shortcutToggleFullscreen".to_owned(),
                Value::String("F11".to_owned()),
            );
            self.values.insert(
                "shortcutScreenshot".to_owned(),
                Value::String("Ctrl+F11".to_owned()),
            );
            if self
                .values
                .get("statsOverlayPosition")
                .and_then(Value::as_str)
                == Some("bottom-left")
            {
                self.values.insert(
                    "statsOverlayPosition".to_owned(),
                    Value::String("top-right".to_owned()),
                );
            }
        }
    }

    fn apply_steam_deck_identity_default(&mut self, on_steam_deck: bool) -> bool {
        if !on_steam_deck || self.passthrough.contains_key(STEAM_DECK_IDENTITY_POLICY) {
            return false;
        }
        self.values
            .insert("identifyAsSteamDeck".to_owned(), json!(true));
        self.passthrough
            .insert(STEAM_DECK_IDENTITY_POLICY.to_owned(), json!(true));
        true
    }

    fn save(&self) -> io::Result<()> {
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        tighten_settings_files(&self.path)?;
        let temporary = self.path.with_extension("json.tmp");
        let backup = self.path.with_extension("json.bak");
        let mut persisted = self.passthrough.clone();
        persisted.extend(self.values.clone());
        let data = serde_json::to_vec_pretty(&persisted).map_err(io::Error::other)?;
        write_private_settings(&temporary, &data)?;
        if let Ok(previous) = read_settings_data(&self.path, LoadPolicy::ReadWrite)
            && serde_json::from_slice::<Map<String, Value>>(&previous).is_ok()
        {
            write_private_settings(&backup, &previous)?;
        }
        fs::rename(&temporary, &self.path)?;
        Ok(())
    }
}

fn open_settings_file(path: &Path, write: bool) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(write).create(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Settings path is not a regular file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Settings file has other hard links",
            ));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Settings path is a reparse point",
            ));
        }
    }
    Ok(file)
}

fn tighten_settings_permissions(file: &fs::File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

fn tighten_settings_files(path: &Path) -> io::Result<()> {
    for extension in ["json", "json.tmp", "json.bak", "json.corrupt"] {
        let destination = path.with_extension(extension);
        if fs::symlink_metadata(&destination).is_ok_and(|metadata| metadata.is_dir()) {
            continue;
        }
        match open_settings_file(&destination, false) {
            Ok(file) => tighten_settings_permissions(&file)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn write_private_settings(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = open_settings_file(path, true)?;
    tighten_settings_permissions(&file)?;
    file.set_len(0)?;
    file.write_all(data)?;
    file.sync_all()
}

pub(crate) fn on_steam_deck() -> bool {
    is_steam_deck(Path::new(DMI_DIRECTORY))
}

fn is_steam_deck(dmi_directory: &Path) -> bool {
    let read = |name: &str| fs::read_to_string(dmi_directory.join(name)).unwrap_or_default();
    read("board_vendor").trim() == "Valve"
        && matches!(read("product_name").trim(), "Jupiter" | "Galileo")
}

fn read_persisted_settings(path: &Path, policy: LoadPolicy) -> Option<Map<String, Value>> {
    serde_json::from_slice(&read_settings_data(path, policy).ok()?).ok()
}

fn read_settings_data(path: &Path, policy: LoadPolicy) -> io::Result<Vec<u8>> {
    let limit = match policy {
        LoadPolicy::ReadOnly => MAXIMUM_BOOTSTRAP_SETTINGS_BYTES,
        LoadPolicy::ReadWrite => u64::MAX,
    };
    let mut data = Vec::new();
    open_settings_file(path, false)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Settings file exceeds the read limit",
        ));
    }
    Ok(data)
}

fn validate_bounded_string(value: &Value, key: &str, maximum_bytes: usize) -> Result<(), String> {
    let value = value
        .as_str()
        .ok_or_else(|| format!("{key} must be a string"))?;
    if value.len() > maximum_bytes || value.contains('\0') {
        return Err(format!(
            "{key} must be at most {maximum_bytes} bytes without NUL characters"
        ));
    }
    Ok(())
}

fn normalize_game_collections(mut value: Value) -> Result<Value, String> {
    let collections = value
        .as_array_mut()
        .ok_or_else(|| "gameCollections must be an array".to_owned())?;
    if collections.len() > 100 {
        return Err("gameCollections must contain at most 100 collections".to_owned());
    }
    let mut collection_ids = HashSet::new();
    for (index, collection) in collections.iter_mut().enumerate() {
        let invalid = || format!("gameCollections[{index}] must contain id, name and gameIds");
        let collection = collection.as_object_mut().ok_or_else(invalid)?;
        if collection.len() != 3 {
            return Err(format!(
                "gameCollections[{index}] must contain only id, name and gameIds"
            ));
        }
        let id = collection
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        if id.trim().is_empty() || id.chars().count() > 128 {
            return Err(format!(
                "gameCollections[{index}].id must be nonempty and at most 128 characters"
            ));
        }
        if !collection_ids.insert(id.to_owned()) {
            return Err(format!("gameCollections[{index}].id must be unique"));
        }
        let name = collection
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?
            .trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(format!(
                "gameCollections[{index}].name must be nonempty and at most 80 characters after trimming"
            ));
        }
        let name = name.to_owned();
        let game_ids = collection
            .get("gameIds")
            .and_then(Value::as_array)
            .ok_or_else(invalid)?;
        if game_ids.len() > 10_000 {
            return Err(format!(
                "gameCollections[{index}].gameIds must contain at most 10000 IDs"
            ));
        }
        let mut seen = HashSet::new();
        for game_id in game_ids {
            let game_id = game_id
                .as_str()
                .ok_or_else(|| format!("gameCollections[{index}].gameIds must contain strings"))?;
            if game_id.trim().is_empty() || game_id.chars().count() > 128 {
                return Err(format!(
                    "gameCollections[{index}].gameIds must contain nonempty IDs of at most 128 characters"
                ));
            }
            if !seen.insert(game_id) {
                return Err(format!(
                    "gameCollections[{index}].gameIds must contain unique IDs"
                ));
            }
        }
        collection.insert("name".to_owned(), Value::String(name));
    }
    Ok(value)
}

fn is_valid_resolution(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|value| value.split_once('x'))
        .and_then(|(width, height)| Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?)))
        .is_some_and(|(width, height)| {
            (640..=7680).contains(&width)
                && (480..=4320).contains(&height)
                && width % 2 == 0
                && height % 2 == 0
        })
}

fn normalize_resolution(values: &mut Map<String, Value>) {
    if !is_valid_resolution(&values["resolution"]) {
        values.insert("resolution".to_owned(), json!("1920x1080"));
    }
}

pub fn resolve_data_dir(data_dir: Option<PathBuf>) -> PathBuf {
    data_dir.unwrap_or_else(|| {
        let primary = default_data_dir();
        select_existing_data_dir(primary.clone(), legacy_data_dirs(&primary))
    })
}

fn select_existing_data_dir(
    primary: PathBuf,
    legacy_candidates: impl IntoIterator<Item = PathBuf>,
) -> PathBuf {
    if primary.exists() {
        return primary;
    }
    legacy_candidates
        .into_iter()
        .find(|candidate| candidate.exists())
        .unwrap_or(primary)
}

fn normalize_choice(values: &mut Map<String, Value>, key: &str, choices: &[&str], fallback: &str) {
    let valid = values
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|value| choices.contains(&value));
    if !valid {
        values.insert(key.to_owned(), Value::String(fallback.to_owned()));
    }
}

fn clamp_integer(
    values: &mut Map<String, Value>,
    key: &str,
    minimum: i64,
    maximum: i64,
    fallback: i64,
) {
    let value = values
        .get(key)
        .and_then(Value::as_i64)
        .unwrap_or(fallback)
        .clamp(minimum, maximum);
    values.insert(key.to_owned(), Value::Number(value.into()));
}

fn clamp_bitrate_mbps(values: &mut Map<String, Value>) {
    let stored = bitrate_mbps(values.get("maxBitrateMbps")).unwrap_or_else(|| Value::from(75));
    values.insert("maxBitrateMbps".to_owned(), stored);
}

/// A finite bitrate clamped like the saved `maxBitrateMbps`, or `None` for anything else.
pub fn bitrate_mbps(value: Option<&Value>) -> Option<Value> {
    // 0.22 Mbps is 220 kbps. Whole numbers stay integers so existing settings
    // and the 10–200 Mbps slider keep their previous JSON shape.
    let raw = value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())?;
    let value = (raw.clamp(0.22, 200.0) * 100.0).round() / 100.0;
    Some(if (value - value.round()).abs() < 1e-9 {
        Value::from(value.round() as i64)
    } else {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .unwrap_or_else(|| Value::from(75))
    })
}

/// Game ID to the stream fields that game overrides. Each field passes the same checks as its
/// global setting, except that an invalid field is dropped instead of reset to a default, so the
/// game falls back to the global value. Unknown fields, empty entries and keys that are blank or
/// too long are dropped; at most `MAXIMUM_GAME_STREAM_OVERRIDES` entries are kept, in key order.
fn normalize_game_stream_overrides(value: &Value) -> Map<String, Value> {
    let mut normalized = Map::new();
    for (key, entry) in value.as_object().into_iter().flatten() {
        if normalized.len() >= MAXIMUM_GAME_STREAM_OVERRIDES {
            break;
        }
        let Some(key) = game_stream_override_key(key).filter(|key| !normalized.contains_key(*key))
        else {
            continue;
        };
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let mut fields = Map::new();
        if let Some(resolution) = entry
            .get("resolution")
            .filter(|value| is_valid_resolution(value))
        {
            fields.insert("resolution".to_owned(), resolution.clone());
        }
        if let Some(fps) = entry.get("fps").and_then(Value::as_i64) {
            fields.insert("fps".to_owned(), json!(fps.clamp(30, 360)));
        }
        if let Some(bitrate) = bitrate_mbps(entry.get("maxBitrateMbps")) {
            fields.insert("maxBitrateMbps".to_owned(), bitrate);
        }
        if !fields.is_empty() {
            normalized.insert(key.to_owned(), Value::Object(fields));
        }
    }
    normalized
}

/// The trimmed game ID a per-game stream override is stored under, or `None` when it is blank or
/// too long to be one.
pub fn game_stream_override_key(catalog_app_id: &str) -> Option<&str> {
    let key = catalog_app_id.trim();
    (!key.is_empty() && key.chars().count() <= MAXIMUM_GAME_STREAM_OVERRIDE_KEY_CHARS)
        .then_some(key)
}

/// The stream settings a launch of `catalog_app_id` uses: the global settings with that game's
/// overrides on top. Sessions without a known game use the global settings. The override map
/// itself is left out because nothing downstream of a launch reads it.
pub fn effective_stream_settings(settings: &Value, catalog_app_id: Option<&str>) -> Value {
    let mut effective = settings.clone();
    let overrides = effective
        .as_object_mut()
        .and_then(|values| values.remove(GAME_STREAM_OVERRIDES));
    let entry = catalog_app_id
        .and_then(game_stream_override_key)
        .and_then(|key| overrides.as_ref()?.get(key)?.as_object());
    if let (Some(entry), Some(values)) = (entry, effective.as_object_mut()) {
        for field in GAME_STREAM_OVERRIDE_FIELDS {
            if let Some(value) = entry.get(field) {
                values.insert(field.to_owned(), value.clone());
            }
        }
    }
    effective
}

/// The settings `streamer.prepare` uses: the owned session's game overrides, then the optional
/// session-only `sessionMaxBitrateMbps` and `sessionCodec`, which are never saved. A present
/// value that is not a finite number or a known codec is refused.
pub fn prepared_stream_settings(settings: &Value, params: &Value) -> Result<Value, String> {
    let mut effective =
        effective_stream_settings(settings, params["session"]["catalogAppId"].as_str());
    match params.get("sessionMaxBitrateMbps") {
        None | Some(Value::Null) => {}
        Some(value) => {
            effective["maxBitrateMbps"] = bitrate_mbps(Some(value))
                .ok_or_else(|| "sessionMaxBitrateMbps must be a number".to_owned())?;
        }
    }
    match params.get("sessionCodec") {
        None | Some(Value::Null) => {}
        Some(value) => {
            effective["codec"] = value
                .as_str()
                .filter(|codec| ["auto", "h264", "h265", "av1"].contains(codec))
                .map(Value::from)
                .ok_or_else(|| "sessionCodec must be auto, h264, h265 or av1".to_owned())?;
        }
    }
    Ok(effective)
}

fn clamp_number(
    values: &mut Map<String, Value>,
    key: &str,
    minimum: f64,
    maximum: f64,
    fallback: f64,
) {
    let value = values
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(fallback)
        .clamp(minimum, maximum);
    values.insert(
        key.to_owned(),
        serde_json::Number::from_f64(value).map_or(Value::from(fallback), Value::Number),
    );
}

fn normalize_types(values: &mut Map<String, Value>) {
    let expected = defaults();
    for (key, default) in expected {
        let valid = values.get(&key).is_some_and(|value| match &default {
            Value::Bool(_) => value.is_boolean(),
            Value::String(_) => value.is_string(),
            Value::Number(_) => value.is_number(),
            Value::Array(_) => value.is_array(),
            Value::Object(_) => value.is_object(),
            Value::Null => value.is_null() || value.is_number(),
        });
        if !valid {
            values.insert(key, default);
        }
    }
}

fn normalize_recent_ids(values: &mut Map<String, Value>, key: &str, limit: usize) {
    let mut ids = Vec::new();
    for id in values[key].as_array().into_iter().flatten().rev() {
        if ids.len() == limit {
            break;
        }
        if id
            .as_str()
            .is_some_and(|id| !id.is_empty() && id.len() <= 256)
            && !ids.contains(id)
        {
            ids.push(id.clone());
        }
    }
    ids.reverse();
    values.insert(key.to_owned(), Value::Array(ids));
}

fn normalize_optional_integer(
    values: &mut Map<String, Value>,
    key: &str,
    minimum: i64,
    maximum: i64,
) {
    let Some(value) = values.get(key) else {
        return;
    };
    if value.is_null() {
        return;
    }
    let normalized = value.as_i64().map(|value| value.clamp(minimum, maximum));
    values.insert(
        key.to_owned(),
        normalized.map_or(Value::Null, |value| Value::Number(value.into())),
    );
}

fn canonical_shortcut(chord: &str) -> String {
    let mut parts = chord
        .split('+')
        .map(|part| part.trim().to_ascii_lowercase())
        .map(|part| {
            if part == "control" {
                "ctrl".to_owned()
            } else {
                part
            }
        })
        .collect::<Vec<_>>();
    let key = parts.pop().unwrap_or_default();
    parts.sort();
    parts.dedup();
    parts.push(key);
    parts.join("+")
}

fn normalize_bounded_strings(values: &mut Map<String, Value>) {
    for (key, maximum) in [
        ("region", 256_usize),
        ("regionProviderIdpId", 256_usize),
        ("sessionProxyUrl", 2_048),
        ("nativeStreamerExecutablePath", 2_048),
        ("microphoneDeviceId", 512),
        ("telemetryInstallId", 128),
        ("lastSeenReleaseHighlightsVersion", 128),
    ] {
        let value = values
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(maximum)
            .collect::<String>();
        values.insert(key.to_owned(), Value::String(value));
    }
    for key in SHORTCUT_KEYS {
        let value = values
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(80)
            .collect::<String>();
        values.insert(key.to_owned(), Value::String(value));
    }
    let favorites = values["favoriteGameIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|value| value.chars().take(128).collect::<String>())
        .filter(|value| !value.is_empty())
        .take(500)
        .map(Value::String)
        .collect();
    values.insert("favoriteGameIds".to_owned(), Value::Array(favorites));

    let hidden_games = values["hiddenGameIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|value| value.chars().take(128).collect::<String>())
        .filter(|value| !value.is_empty())
        .take(500)
        .map(Value::String)
        .collect();
    values.insert("hiddenGameIds".to_owned(), Value::Array(hidden_games));

    let tile_sizes = values["homeTileSizes"]
        .as_object()
        .into_iter()
        .flat_map(|entries| entries.iter())
        .filter_map(|(id, value)| {
            let id = id.chars().take(128).collect::<String>();
            let size = value.as_str()?;
            (!id.is_empty() && matches!(size, "square" | "wide"))
                .then(|| (id, Value::String(size.to_owned())))
        })
        .take(500)
        .collect();
    values.insert("homeTileSizes".to_owned(), Value::Object(tile_sizes));

    values.insert(
        GAME_STREAM_OVERRIDES.to_owned(),
        Value::Object(normalize_game_stream_overrides(
            &values[GAME_STREAM_OVERRIDES],
        )),
    );

    values.insert(
        "controllerProfiles".to_owned(),
        Value::Object(normalize_controller_profiles(&values["controllerProfiles"])),
    );
}

fn normalize_controller_profiles(value: &Value) -> Map<String, Value> {
    let mut profiles: Vec<(String, Map<String, Value>, i64)> = value
        .as_object()
        .into_iter()
        .flat_map(|entries| entries.iter())
        .filter_map(|(key, profile)| {
            let key = key.trim();
            if key.is_empty() || key.chars().count() > MAXIMUM_CONTROLLER_PROFILE_KEY_CHARS {
                return None;
            }
            let profile = profile.as_object()?;
            let mut normalized = Map::new();
            for (field, maximum) in CONTROLLER_PROFILE_TUNING {
                if let Some(value) = profile.get(field).and_then(Value::as_i64) {
                    normalized.insert(field.to_owned(), json!(value.clamp(0, maximum)));
                }
            }
            for field in CONTROLLER_PROFILE_MAPPING {
                let value = profile
                    .get(field)
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty() && is_controller_mapping_value(value));
                if let Some(value) = value {
                    normalized.insert(field.to_owned(), Value::String(value.to_owned()));
                }
            }
            let game_layouts = normalize_controller_game_layouts(profile.get("gameLayouts"));
            if !game_layouts.is_empty() {
                normalized.insert("gameLayouts".to_owned(), Value::Object(game_layouts));
            }
            if normalized.is_empty() {
                return None;
            }
            if let Some(name) = profile.get("name").and_then(Value::as_str) {
                let name: String = name
                    .trim()
                    .chars()
                    .take(MAXIMUM_CONTROLLER_PROFILE_NAME_CHARS)
                    .collect();
                if !name.is_empty() {
                    normalized.insert("name".to_owned(), Value::String(name));
                }
            }
            let last_seen = profile
                .get("lastSeen")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0);
            normalized.insert("lastSeen".to_owned(), json!(last_seen));
            Some((key.to_owned(), normalized, last_seen))
        })
        .collect();
    profiles.sort_by(|left, right| right.2.cmp(&left.2).then_with(|| left.0.cmp(&right.0)));
    profiles
        .into_iter()
        .take(MAXIMUM_CONTROLLER_PROFILES)
        .map(|(key, profile, _)| (key, Value::Object(profile)))
        .collect()
}

fn is_controller_mapping_value(value: &str) -> bool {
    value.len() <= MAXIMUM_CONTROLLER_PROFILE_MAPPING_CHARS
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b':' || byte == b'-')
}

/// Game key to layout ID, or to `""` for no layout in that game. Keys are trimmed and lowercased
/// as Qt looks them up; the first entry wins when two keys meet, and anything else is dropped.
fn normalize_controller_game_layouts(value: Option<&Value>) -> Map<String, Value> {
    let mut normalized = Map::new();
    for (key, layout) in value.and_then(Value::as_object).into_iter().flatten() {
        if normalized.len() >= MAXIMUM_CONTROLLER_GAME_LAYOUTS {
            break;
        }
        let key = key.trim().to_lowercase();
        let Some(layout) = layout
            .as_str()
            .filter(|layout| is_controller_mapping_value(layout))
        else {
            continue;
        };
        if key.is_empty()
            || key.chars().count() > MAXIMUM_CONTROLLER_GAME_KEY_CHARS
            || normalized.contains_key(&key)
        {
            continue;
        }
        normalized.insert(key, Value::String(layout.to_owned()));
    }
    normalized
}

/// Measured frame-generation capability per preset. Keys are opaque strings composed by
/// the shell (engine, GPU, resolution and frame rate); values record the measurement and
/// the factors that fit. Entries are bounded in count, key length and field ranges, and
/// anything that is not a well-formed profile is dropped.
pub const FRAME_GENERATION_PROFILES: &str = "frameGenerationProfiles";
const MAXIMUM_FRAME_GENERATION_PROFILES: usize = 64;
const MAXIMUM_FRAME_GENERATION_PROFILE_KEY_BYTES: usize = 192;
const MAXIMUM_FRAME_GENERATION_TEXT_BYTES: usize = 128;

fn normalize_frame_generation_profiles(values: &mut Map<String, Value>) {
    let mut normalized = Map::new();
    if let Some(profiles) = values[FRAME_GENERATION_PROFILES].as_object() {
        let mut keys: Vec<&String> = profiles.keys().collect();
        keys.sort();
        for key in keys {
            if normalized.len() >= MAXIMUM_FRAME_GENERATION_PROFILES {
                break;
            }
            if key.is_empty()
                || key.len() > MAXIMUM_FRAME_GENERATION_PROFILE_KEY_BYTES
                || key.contains('\0')
            {
                continue;
            }
            let Some(profile) = profiles[key].as_object() else {
                continue;
            };
            let text = |field: &str| -> String {
                profile
                    .get(field)
                    .and_then(Value::as_str)
                    .filter(|value| {
                        value.len() <= MAXIMUM_FRAME_GENERATION_TEXT_BYTES && !value.contains('\0')
                    })
                    .unwrap_or("")
                    .to_owned()
            };
            let number = |field: &str, minimum: f64, maximum: f64| -> f64 {
                profile
                    .get(field)
                    .and_then(Value::as_f64)
                    .filter(|value| value.is_finite())
                    .map(|value| value.clamp(minimum, maximum))
                    .unwrap_or(0.0)
            };
            let mut allowed: Vec<i64> = profile
                .get("allowed")
                .and_then(Value::as_array)
                .map(|factors| {
                    factors
                        .iter()
                        .filter_map(Value::as_i64)
                        .filter(|factor| (2..=4).contains(factor))
                        .collect()
                })
                .unwrap_or_default();
            allowed.sort_unstable();
            allowed.dedup();
            let (Some(width), Some(height)) = (
                profile.get("width").and_then(Value::as_i64),
                profile.get("height").and_then(Value::as_i64),
            ) else {
                continue;
            };
            if !(16..=16_384).contains(&width) || !(16..=16_384).contains(&height) {
                continue;
            }
            let fps = profile
                .get("fps")
                .and_then(Value::as_i64)
                .map(|fps| fps.clamp(0, 360))
                .unwrap_or(0);
            normalized.insert(
                key.clone(),
                json!({
                    "engine": text("engine"),
                    "gpu": text("gpu"),
                    "width": width,
                    "height": height,
                    "fps": fps,
                    "refreshHz": number("refreshHz", 0.0, 1_000.0),
                    "p50Ms": number("p50Ms", 0.0, 10_000.0),
                    "p95Ms": number("p95Ms", 0.0, 10_000.0),
                    "p95Ms3": number("p95Ms3", 0.0, 10_000.0),
                    "p95Ms4": number("p95Ms4", 0.0, 10_000.0),
                    "maxMs": number("maxMs", 0.0, 10_000.0),
                    "frames": number("frames", 0.0, 1_000_000.0) as i64,
                    "gpuTimed": profile.get("gpuTimed").and_then(Value::as_bool).unwrap_or(false),
                    "engineMaxFactor": profile.get("engineMaxFactor").and_then(Value::as_i64).map(|factor| factor.clamp(2, 4)).unwrap_or(2),
                    "allowed": allowed,
                    "testedAt": text("testedAt"),
                    "version": profile.get("version").and_then(Value::as_i64).unwrap_or(1).clamp(1, 1_000),
                }),
            );
        }
    }
    values.insert(
        FRAME_GENERATION_PROFILES.to_owned(),
        Value::Object(normalized),
    );
}

fn normalize_nested_settings(values: &mut Map<String, Value>) {
    let mut interpolation = values["frameInterpolation"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let enabled = interpolation
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let factor = interpolation
        .get("factor")
        .and_then(Value::as_i64)
        .unwrap_or(2)
        .clamp(2, 4);
    let quality = interpolation
        .get("quality")
        .and_then(Value::as_i64)
        .unwrap_or(480)
        .clamp(120, 1_080);
    interpolation.clear();
    interpolation.insert("enabled".to_owned(), Value::Bool(enabled));
    interpolation.insert("factor".to_owned(), Value::Number(factor.into()));
    interpolation.insert("quality".to_owned(), Value::Number(quality.into()));
    values.insert(
        "frameInterpolation".to_owned(),
        Value::Object(interpolation),
    );

    let mut shader = values["videoShader"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut normalized = Map::new();
    normalized.insert(
        "enabled".to_owned(),
        Value::Bool(
            shader
                .remove("enabled")
                .and_then(|value| value.as_bool())
                .unwrap_or(false),
        ),
    );
    for (key, fallback, minimum, maximum) in [
        ("sharpen", 40, 0, 100),
        ("saturation", 100, 0, 200),
        ("contrast", 100, 0, 200),
        ("brightness", 100, 0, 200),
        ("vibrance", 0, -100, 100),
        ("filmGrain", 0, 0, 100),
    ] {
        let value = shader
            .remove(key)
            .and_then(|value| value.as_i64())
            .unwrap_or(fallback)
            .clamp(minimum, maximum);
        normalized.insert(key.to_owned(), Value::Number(value.into()));
    }
    values.insert("videoShader".to_owned(), Value::Object(normalized));
}

fn default_data_dir() -> PathBuf {
    if let Some(path) = env::var_os("OPENNOW_DATA_DIR") {
        return PathBuf::from(path);
    }
    #[cfg(target_os = "windows")]
    if let Some(path) = env::var_os("APPDATA") {
        return PathBuf::from(path).join("OpenNOW");
    }
    #[cfg(target_os = "macos")]
    if let Some(path) = env::var_os("HOME") {
        return PathBuf::from(path).join("Library/Application Support/OpenNOW");
    }
    if let Some(path) = env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(path).join("OpenNOW");
    }
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config/OpenNOW")
}

fn legacy_data_dirs(primary: &Path) -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let mut candidates = Vec::new();
        if let Some(parent) = primary.parent() {
            candidates.push(parent.join("opennow"));
        }
        candidates
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = primary;
        Vec::new()
    }
}

fn defaults() -> Map<String, Value> {
    json!({
        "onboardingCompleted":false,
        "resolution":"1920x1080", "aspectRatio":"16:9", "posterSizeScale":1.05,
        "fps":60, "frameGeneration":"off", "frameGenerationMode":"off", "frameGenerationTargetFps":0, "frameGenerationDisplayHz":0, "frameGenerationProfiles":{}, "upscaling":"off", "upscalingSharpness":10, "upscalingDenoise":0,
        "maxBitrateMbps":75, "saveBandwidth":false, "recordingBitrateMbps":null,
        "recordingResolution":"720p", "recordingFps":30, "streamClientMode":"native",
        "replayBufferEnabled":false, "replayBufferSeconds":30, "replayBufferMemoryMiB":256,
        "nativeVideoBackend":"auto", "nativeStreamerExecutablePath":"", "audioOutputDevice":"",
        "windowsGpuDeviceId":"",
        "nativeCloudGsyncMode":"auto", "nativeD3dFullscreenMode":"auto",
        "nativeExternalRenderer":false, "transportMode":"nvst", "allianceWebrtcCompatibility":false, "webrtcCompatibilityMode":"auto", "showNativeStreamerStats":false,
        "codec":"auto", "fallbackCodec":"auto", "decoderPreference":"auto",
        "encoderPreference":"auto", "colorQuality":"8bit_420", "enableHdr":false, "region":"", "regionProviderIdpId":"", "providerRegions":{},
        "suppressTenBitWarning":false,
        "sessionProxyEnabled":false, "sessionProxyUrl":"", "clipboardPaste":false, "stretchToFill":false, "networkTest":false,
        "suppressAwdlWhileStreaming":false,
        "enableGyroscopeControls":false, "steamControllerCompatibilityMode":false,
        "nativeCursorOverlay":true, "macPointerLockEnabled":true, "mouseSensitivity":1, "mouseAcceleration":1,
        "shortcutToggleStats":"Ctrl+N", "shortcutTogglePointerLock":"F8",
        "shortcutToggleFullscreen":"F11", "shortcutStopStream":"Ctrl+Shift+Q",
        "shortcutToggleAntiAfk":"Ctrl+Shift+K", "shortcutToggleMicrophone":"Ctrl+Shift+M",
        "shortcutScreenshot":"Ctrl+F11", "shortcutToggleRecording":"F12",
        "shortcutSaveClip":"Ctrl+F12", "shortcutToggleFrameGeneration":"Ctrl+Shift+G",
        "microphoneMode":"disabled", "microphoneDeviceId":"", "hideStreamButtons":false,
        "muteWhenOutOfFocus":false, "backgroundStreamReminder":false,
        "showAntiAfkIndicator":true, "antiAfkReminderEveryMinutes":15,
        "antiAfkReminderDurationSeconds":5, "showStatsOnLaunch":false,
        "statsOverlayPosition":"top-right", "hideServerSelector":false, "hideQueueSelector":false,
        "desktopUiScale":1.0, "statsOverlayScale":1.0, "statsOverlayOpacity":85,
        "themeAccentOverride":false,
        "statsShowFps":true, "statsShowRegion":true, "statsShowPing":true,
        "statsShowBitrate":true, "statsShowJitter":true, "statsShowDrops":true,
        "statsShowPacketLoss":true, "statsShowDecode":true, "statsShowLatency":true,
        "statsShowVideo":true, "statsShowClock":true, "statsShowGraphs":true,
        "appAccentColor":"green", "appTheme":"auto", "appLanguage":"system", "themePack":"nocturne", "translucentUI":false,
        "showTileLabels":true,
        "controllerMode":true, "controllerModePromptDismissed":false, "forwardFlightControls":true,
        "swapControllerAB":false,
        "controllerLeftStickDeadzone":5, "controllerRightStickDeadzone":5,
        "controllerVibrationIntensity":100, "controllerProfiles":{},
        "steamInputTrackpadMouse":100, "steamInputStickMouse":100, "steamInputGyro":100,
        "steamInputScroll":100, "steamInputFlickTurn":4000,
        "reducedMotion":false, "uiSoundsEnabled":true, "confirmQuitWhenIdle":true,
        "launchInConsoleMode":false, "startAsLastUsedAccount":false,
        "desktopRailCollapsed":true, "desktopSidebarHover":true, "desktopBackground":"art",
        "desktopBackgroundImage":"", "desktopBackgroundOpacity":30,
        "switchToConsoleOnPad":false, "leaveConsoleOnPointer":true,
        "autoFullScreen":true, "favoriteGameIds":[], "hiddenGameIds":[], "hdrNoticeShownGameIds":[], "gameCollections":[], "homeTileSizes":{}, "gameStreamOverrides":{}, "sessionCounterEnabled":false,
        "showSessionReport":true, "showSessionTimeRemainingInStatsOverlay":false,
        "sessionClockShowEveryMinutes":60, "sessionClockShowDurationSeconds":30,
        "windowX":null, "windowY":null, "windowWidth":1400, "windowHeight":900, "keyboardLayout":"en-US",
        "gameLanguage":"en_US", "enablePersistingInGameSettings":true, "enableL4S":false,
        "identifyAsSteamDeck":false, "steamBigPictureMode":false,
        "enableCloudGsync":false, "discordRichPresence":false,
        "autoCheckForUpdates":true, "autoDownloadUpdates":false,
        "updateChannel":crate::version::update_channel(crate::version::APPLICATION_VERSION),
        "allowEscapeToExitFullscreen":false, "lastSeenReleaseHighlightsVersion":"",
        "videoShader":{"enabled":false,"sharpen":40,"saturation":100,"contrast":100,"brightness":100,"vibrance":0,"filmGrain":0},
        "frameInterpolation":{"enabled":false,"factor":2,"quality":480},
        "errorReportingConsent":"unset", "automaticBugReports":"unset", "telemetryInstallId":""
    })
    .as_object()
    .cloned()
    .map(|mut values| {
        values.insert(
            crate::dlss::SETTING.to_owned(),
            crate::dlss::default_overrides(),
        );
        values
    })
    .expect("settings defaults are an object")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(unix)]
    fn settings_mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn settings_files_are_private_under_umask_022() {
        const CHILD: &str = "OPENNOW_SETTINGS_PERMISSIONS_TEST_CHILD";
        if env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "settings::tests::settings_files_are_private_under_umask_022",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        unsafe { libc::umask(0o022) };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let backup = path.with_extension("json.bak");
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        store
            .set(
                "sessionProxyUrl",
                json!("http://fixture:synthetic@localhost:8080"),
            )
            .unwrap();
        assert_eq!(settings_mode(&path), 0o600);
        for width in [1600, 1800, 1920] {
            let previous = fs::read(&path).unwrap();
            store.set("windowWidth", json!(width)).unwrap();
            assert_eq!(settings_mode(&path), 0o600);
            assert_eq!(settings_mode(&backup), 0o600);
            assert_eq!(fs::read(&backup).unwrap(), previous);
        }
    }

    #[cfg(unix)]
    #[test]
    fn settings_writable_load_tightens_all_existing_copies_but_read_only_does_not() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        store
            .set("windowsGpuDeviceId", json!("fixture-gpu"))
            .unwrap();
        let bytes = fs::read(&path).unwrap();
        let copies = [
            path.clone(),
            path.with_extension("json.bak"),
            path.with_extension("json.tmp"),
            path.with_extension("json.corrupt"),
        ];
        for copy in &copies {
            fs::write(copy, &bytes).unwrap();
            fs::set_permissions(copy, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let modified: Vec<_> = copies
            .iter()
            .map(|copy| fs::metadata(copy).unwrap().modified().unwrap())
            .collect();
        assert_eq!(
            SettingsStore::windows_gpu_device_id_read_only(Some(directory.path().to_owned()))
                .unwrap(),
            "fixture-gpu"
        );
        for (copy, modified) in copies.iter().zip(&modified) {
            assert_eq!(settings_mode(copy), 0o644);
            assert_eq!(fs::read(copy).unwrap(), bytes);
            assert_eq!(fs::metadata(copy).unwrap().modified().unwrap(), *modified);
        }
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        for copy in &copies {
            assert_eq!(settings_mode(copy), 0o600);
            assert_eq!(fs::read(copy).unwrap(), bytes);
        }
        fs::set_permissions(
            path.with_extension("json.tmp"),
            fs::Permissions::from_mode(0o666),
        )
        .unwrap();
        fs::set_permissions(
            path.with_extension("json.bak"),
            fs::Permissions::from_mode(0o666),
        )
        .unwrap();
        store.set("windowWidth", json!(1600)).unwrap();
        assert_eq!(settings_mode(&path), 0o600);
        assert_eq!(settings_mode(&path.with_extension("json.bak")), 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn settings_backup_recovery_tightens_insecure_files() {
        use std::os::unix::fs::PermissionsExt;
        for corrupt in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("settings.json");
            let backup = path.with_extension("json.bak");
            let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
            store.set("windowWidth", json!(1600)).unwrap();
            let bytes = fs::read(&path).unwrap();
            fs::rename(&path, &backup).unwrap();
            fs::set_permissions(&backup, fs::Permissions::from_mode(0o644)).unwrap();
            if corrupt {
                fs::write(&path, b"{").unwrap();
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            }
            SettingsStore::windows_gpu_device_id_read_only(Some(directory.path().to_owned()))
                .unwrap();
            assert_eq!(settings_mode(&backup), 0o644);
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            if corrupt {
                assert_eq!(settings_mode(&path), 0o644);
                assert_eq!(fs::read(&path).unwrap(), b"{");
            } else {
                assert!(!path.exists());
            }
            assert_eq!(
                SettingsStore::load(Some(directory.path().to_owned()))
                    .unwrap()
                    .all()["windowWidth"],
                json!(1600)
            );
            assert_eq!(settings_mode(&path), 0o600);
            assert_eq!(settings_mode(&backup), 0o600);
            assert_eq!(fs::read(&backup).unwrap(), bytes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn settings_reject_symlink_and_hard_link_destinations_without_touching_targets() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        for extension in ["json", "json.tmp", "json.bak", "json.corrupt"] {
            for hard_link in [false, true] {
                let directory = tempfile::tempdir().unwrap();
                let path = directory.path().join("settings.json");
                let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
                store.set("windowWidth", json!(1600)).unwrap();
                let target = directory.path().join("unrelated");
                fs::write(&target, b"unrelated data").unwrap();
                fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
                let destination = path.with_extension(extension);
                if destination.exists() {
                    fs::remove_file(&destination).unwrap();
                }
                if hard_link {
                    fs::hard_link(&target, &destination).unwrap();
                } else {
                    symlink(&target, &destination).unwrap();
                }
                let before = store.all();
                assert!(
                    store.set("windowWidth", json!(1800)).is_err(),
                    "save accepted {extension}"
                );
                assert_eq!(store.all(), before);
                assert!(
                    SettingsStore::load(Some(directory.path().to_owned())).is_err(),
                    "load accepted {extension}"
                );
                assert_eq!(fs::read(&target).unwrap(), b"unrelated data");
                assert_eq!(settings_mode(&target), 0o644);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn settings_permission_migration_errors_do_not_replace_the_primary() {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let backup = path.with_extension("json.bak");
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        store.set("windowWidth", json!(1600)).unwrap();
        let before = store.all();
        let bytes = fs::read(&path).unwrap();
        fs::write(&backup, &bytes).unwrap();
        fs::set_permissions(&backup, fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.path().to_owned()))
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(store.set("windowWidth", json!(1800)).is_err());
        assert_eq!(store.all(), before);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::set_permissions(&backup, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn settings_reject_dangling_symlink_destinations() {
        use std::os::unix::fs::symlink;
        for extension in ["json", "json.tmp", "json.bak"] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("settings.json");
            let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
            store.set("windowWidth", json!(1600)).unwrap();
            let target = directory.path().join("must-not-be-created");
            let destination = path.with_extension(extension);
            if destination.exists() {
                fs::remove_file(&destination).unwrap();
            }
            symlink(&target, destination).unwrap();
            assert!(store.set("windowWidth", json!(1800)).is_err());
            assert!(SettingsStore::load(Some(directory.path().to_owned())).is_err());
            assert!(!target.exists());
        }
    }

    #[test]
    fn hdr_notice_history_keeps_the_newest_two_hundred_distinct_ids() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(store.all()[HDR_NOTICE_SHOWN], json!([]));
        let mut ids: Vec<Value> = (0..205).map(|id| json!(id.to_string())).collect();
        ids.extend([json!("7"), json!(""), json!(42), json!("x".repeat(257))]);
        store.set(HDR_NOTICE_SHOWN, Value::Array(ids)).unwrap();
        let kept = store.all()[HDR_NOTICE_SHOWN].as_array().unwrap().clone();
        assert_eq!(kept.len(), MAXIMUM_HDR_NOTICE_SHOWN);
        assert_eq!(kept.first(), Some(&json!("5")));
        assert_eq!(kept.last(), Some(&json!("7")));
        assert!(!kept.contains(&json!("4")));
        assert_eq!(kept.iter().filter(|id| **id == "7").count(), 1);
        let reloaded = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(reloaded.all()[HDR_NOTICE_SHOWN], Value::Array(kept));
    }

    #[test]
    fn settings_backup_recovers_missing_and_corrupt_primary_without_bootstrap_writes() {
        for corrupt in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("settings.json");
            let backup = path.with_extension("json.bak");
            let temporary = path.with_extension("json.tmp");
            let mut original = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
            original
                .set("windowsGpuDeviceId", json!("fixture-gpu"))
                .unwrap();
            original.set("windowWidth", json!(1600)).unwrap();
            let expected = original.all();
            let bytes = fs::read(&path).unwrap();
            fs::rename(&path, &backup).unwrap();
            fs::write(&temporary, b"interrupted write").unwrap();
            if corrupt {
                fs::write(&path, b"{").unwrap();
            }
            assert_eq!(
                SettingsStore::windows_gpu_device_id_read_only(Some(directory.path().to_owned()))
                    .unwrap(),
                "fixture-gpu"
            );
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            assert_eq!(fs::read(&temporary).unwrap(), b"interrupted write");
            assert!(!path.with_extension("json.corrupt").exists());
            if corrupt {
                assert_eq!(fs::read(&path).unwrap(), b"{");
            } else {
                assert!(!path.exists());
            }
            let restored = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
            assert_eq!(restored.all(), expected);
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            assert_eq!(
                SettingsStore::load(Some(directory.path().to_owned()))
                    .unwrap()
                    .all(),
                expected
            );
        }
    }

    #[test]
    fn mac_pointer_lock_defaults_on_and_persists_an_explicit_choice() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(store.all()["macPointerLockEnabled"], json!(true));
        store.set("macPointerLockEnabled", json!(false)).unwrap();
        let mut reloaded = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(reloaded.all()["macPointerLockEnabled"], json!(false));
        reloaded.set("macPointerLockEnabled", json!(true)).unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.path().to_owned()))
                .unwrap()
                .all()["macPointerLockEnabled"],
            json!(true)
        );
    }

    #[test]
    fn window_position_persists_across_monitors_and_rejects_non_integers() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(store.all()["windowX"], Value::Null);
        assert_eq!(store.all()["windowY"], Value::Null);
        assert_eq!(store.set("windowX", json!(-1920)).unwrap(), json!(-1920));
        assert_eq!(store.set("windowY", json!(99999)).unwrap(), json!(32767));
        let reloaded = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(reloaded.all()["windowX"], json!(-1920));
        assert_eq!(reloaded.all()["windowY"], json!(32767));
        assert_eq!(store.set("windowX", json!("left")).unwrap(), Value::Null);
    }

    #[test]
    fn settings_recovery_failure_keeps_the_valid_backup() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let backup = path.with_extension("json.bak");
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        store.set("windowWidth", json!(1600)).unwrap();
        let bytes = fs::read(&path).unwrap();
        fs::rename(&path, &backup).unwrap();
        fs::create_dir(path.with_extension("json.tmp")).unwrap();
        assert!(SettingsStore::load(Some(directory.path().to_owned())).is_err());
        assert!(!path.exists());
        assert_eq!(fs::read(&backup).unwrap(), bytes);
    }

    #[test]
    fn settings_backup_failure_keeps_the_primary_and_memory_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        store.set("windowWidth", json!(1600)).unwrap();
        let expected = store.all();
        let bytes = fs::read(&path).unwrap();
        fs::create_dir(path.with_extension("json.bak")).unwrap();
        assert!(store.set("windowWidth", json!(1800)).is_err());
        assert_eq!(store.all(), expected);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn settings_bootstrap_does_not_recover_invalid_or_oversized_backups() {
        let directory = tempfile::tempdir().unwrap();
        let backup = directory.path().join("settings.json.bak");
        for bytes in [
            b"{".to_vec(),
            vec![b' '; MAXIMUM_BOOTSTRAP_SETTINGS_BYTES as usize + 1],
        ] {
            fs::write(&backup, &bytes).unwrap();
            assert_eq!(
                SettingsStore::windows_gpu_device_id_read_only(Some(directory.path().to_owned()))
                    .unwrap(),
                ""
            );
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            assert!(!directory.path().join("settings.json").exists());
        }
    }

    #[test]
    fn language_preferences_are_independent_and_rejected_writes_are_atomic() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        for (key, value) in [
            ("appLanguage", "ja"),
            ("gameLanguage", "es_419"),
            ("keyboardLayout", "ja-JP"),
        ] {
            store.set(key, json!(value)).unwrap();
        }
        let saved = store.all();
        for (key, value) in [
            ("gameLanguage", "auto"),
            ("gameLanguage", "system"),
            ("gameLanguage", "en\nUS"),
            ("keyboardLayout", "en_US"),
            ("keyboardLayout", "m-us"),
        ] {
            assert!(store.set(key, json!(value)).is_err());
            assert_eq!(store.all(), saved);
        }
        assert_eq!(
            SettingsStore::load(Some(directory.path().to_path_buf()))
                .unwrap()
                .all(),
            saved
        );
        store.set("appLanguage", json!("de")).unwrap();
        assert_eq!(store.all()["gameLanguage"], "es_419");
        assert_eq!(store.all()["keyboardLayout"], "ja-JP");
        store.set("gameLanguage", json!("future_001")).unwrap();
        assert_eq!(store.all()["appLanguage"], "de");
        assert_eq!(store.all()["keyboardLayout"], "ja-JP");
        std::fs::create_dir(store.path.with_extension("json.tmp")).unwrap();
        let saved = store.all();
        assert!(store.set("gameLanguage", json!("pt_BR")).is_err());
        assert_eq!(store.all(), saved);
    }

    #[test]
    fn restored_language_ids_are_not_rewritten_but_corrupt_values_never_reach_requests() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("settings.json"),
            json!({
                "gameLanguage":"auto", "keyboardLayout":"unknown", "appLanguage":"fr",
                "onboardingCompleted":true, "qtConsoleModePolicyVersion":1
            })
            .to_string(),
        )
        .unwrap();
        let settings = SettingsStore::load(Some(directory.path().to_path_buf()))
            .unwrap()
            .all();
        assert_eq!(settings["gameLanguage"], "auto");
        assert_eq!(settings["keyboardLayout"], "unknown");
        let mut url = url::Url::parse("https://fixture.invalid/").unwrap();
        crate::language::append_session_preferences(&mut url, &settings);
        assert_eq!(url.query(), Some("keyboardLayout=en-US&languageCode=en_US"));
    }

    #[test]
    fn alliance_webrtc_setting_is_default_off_boolean_and_independent_of_legacy_mode() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        assert_eq!(store.all()["allianceWebrtcCompatibility"], false);
        store.set("transportMode", json!("webrtc")).unwrap();
        assert_eq!(store.all()["transportMode"], "nvst");
        assert_eq!(store.all()["allianceWebrtcCompatibility"], false);
        assert_eq!(
            store
                .set("allianceWebrtcCompatibility", json!("true"))
                .unwrap(),
            false
        );
        store
            .set("allianceWebrtcCompatibility", json!(true))
            .unwrap();
        let restored = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        assert_eq!(restored.all()["allianceWebrtcCompatibility"], true);
        assert_eq!(restored.all()["transportMode"], "nvst");
    }

    #[test]
    fn automatic_webrtc_mode_preserves_manual_overrides_and_migrates_old_opt_in() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        assert_eq!(store.all()["webrtcCompatibilityMode"], "auto");
        for mode in ["off", "on", "auto"] {
            assert_eq!(
                store.set("webrtcCompatibilityMode", json!(mode)).unwrap(),
                mode
            );
            let restored = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
            assert_eq!(restored.all()["webrtcCompatibilityMode"], mode);
            assert_eq!(restored.all()["allianceWebrtcCompatibility"], mode == "on");
        }
        for invalid in [json!(true), json!("unexpected"), Value::Null] {
            assert_eq!(
                store.set("webrtcCompatibilityMode", invalid).unwrap(),
                "auto"
            );
        }
        for (legacy, expected) in [(true, "on"), (false, "auto")] {
            std::fs::write(
                directory.path().join("settings.json"),
                json!({
                    "allianceWebrtcCompatibility":legacy,"onboardingCompleted":true,
                    "qtConsoleModePolicyVersion":1
                })
                .to_string(),
            )
            .unwrap();
            let mut restored = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
            assert_eq!(restored.all()["webrtcCompatibilityMode"], expected);
            restored
                .set("webrtcCompatibilityMode", json!("off"))
                .unwrap();
            let again = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
            assert_eq!(again.all()["webrtcCompatibilityMode"], "off");
        }
    }

    #[test]
    fn provider_region_preferences_are_atomic_isolated_and_persisted() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        store
            .set_provider_region("nvidia", json!("https://nvidia-region.nvidiagrid.net/"))
            .unwrap();
        store
            .set_provider_region("alliance", json!("https://alliance-region.nvidiagrid.net/"))
            .unwrap();
        let restored = SettingsStore::load(Some(directory.path().to_path_buf()))
            .unwrap()
            .all();
        assert_eq!(
            restored["providerRegions"]["nvidia"],
            "https://nvidia-region.nvidiagrid.net/"
        );
        assert_eq!(restored["providerRegions"]["alliance"], restored["region"]);
        assert_eq!(restored["regionProviderIdpId"], "alliance");
        assert!(store.set("providerRegions", json!({})).is_err());
        assert!(
            store
                .set_provider_region("alliance", json!("x".repeat(257)))
                .is_err()
        );
        assert_eq!(store.all(), restored);
        std::fs::create_dir(store.path.with_extension("json.tmp")).unwrap();
        assert!(
            store
                .set_provider_region("nvidia", json!("changed"))
                .is_err()
        );
        assert_eq!(store.all(), restored);
    }

    #[test]
    fn updater_preferences_are_independent_and_preserved() {
        let directory =
            env::temp_dir().join(format!("opennow-update-settings-{}", rand::random::<u64>()));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["autoDownloadUpdates"], json!(false));
        assert_eq!(
            store.all()["updateChannel"],
            json!(crate::version::update_channel(
                crate::version::APPLICATION_VERSION
            ))
        );
        store.set("autoCheckForUpdates", json!(false)).unwrap();
        store.set("autoDownloadUpdates", json!(true)).unwrap();
        store.set("updateChannel", json!("stable")).unwrap();
        let settings = SettingsStore::load(Some(directory.clone())).unwrap().all();
        assert_eq!(settings["autoCheckForUpdates"], json!(false));
        assert_eq!(settings["autoDownloadUpdates"], json!(true));
        assert_eq!(settings["updateChannel"], json!("stable"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn onboarding_new_profile_stays_incomplete_across_unrelated_writes() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-onboarding-new-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["onboardingCompleted"], json!(false));
        assert!(!directory.join("settings.json").exists());
        for (key, value) in [
            ("launchInConsoleMode", json!(true)),
            ("windowWidth", json!(1600)),
            ("windowHeight", json!(1000)),
        ] {
            store.set(key, value).unwrap();
            store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["onboardingCompleted"], json!(false));
        }
        store.set("onboardingCompleted", json!(true)).unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["onboardingCompleted"],
            json!(true)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn onboarding_existing_profiles_migrate_and_persist_completion() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-onboarding-existing-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        for persisted in [
            json!({}),
            json!({"qtConsoleModePolicyVersion": 1, "switchToConsoleOnPad": true}),
        ] {
            fs::write(
                directory.join("settings.json"),
                serde_json::to_vec(&persisted).unwrap(),
            )
            .unwrap();
            let store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["onboardingCompleted"], json!(true));
            if persisted.get("qtConsoleModePolicyVersion").is_some() {
                assert_eq!(store.all()["switchToConsoleOnPad"], json!(true));
            }
            let saved: Value =
                serde_json::from_slice(&fs::read(directory.join("settings.json")).unwrap())
                    .unwrap();
            assert_eq!(saved["onboardingCompleted"], json!(true));
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all()["onboardingCompleted"],
                json!(true)
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn onboarding_explicit_values_survive_migration_and_reset() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-onboarding-reset-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        for completed in [false, true] {
            fs::write(
                directory.join("settings.json"),
                serde_json::to_vec(&json!({"onboardingCompleted": completed})).unwrap(),
            )
            .unwrap();
            let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["onboardingCompleted"], json!(completed));
            store.set("windowWidth", json!(1600)).unwrap();
            store.set("launchInConsoleMode", json!(true)).unwrap();
            store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["onboardingCompleted"], json!(completed));
            let reset = store.reset().unwrap();
            assert_eq!(reset["onboardingCompleted"], json!(completed));
            assert_eq!(reset["windowWidth"], json!(1400));
            assert_eq!(reset["launchInConsoleMode"], json!(false));
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all(),
                reset
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn onboarding_malformed_files_are_new_profiles() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-onboarding-corrupt-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        for contents in ["{", "null", "[]", "true"] {
            fs::write(directory.join("settings.json"), contents).unwrap();
            let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["onboardingCompleted"], json!(false));
            assert_eq!(
                fs::read_to_string(directory.join("settings.json.corrupt")).unwrap(),
                contents
            );
            fs::remove_file(directory.join("settings.json.corrupt")).unwrap();
            store.set("windowWidth", json!(1600)).unwrap();
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all()["onboardingCompleted"],
                json!(false)
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn awdl_suppression_is_opt_in_boolean_and_persisted() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-awdl-setting-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["suppressAwdlWhileStreaming"], json!(false));
        assert_eq!(
            store
                .set("suppressAwdlWhileStreaming", json!(true))
                .unwrap(),
            json!(true)
        );
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["suppressAwdlWhileStreaming"],
            json!(true)
        );
        for invalid in [json!("true"), json!(1), json!(null), json!([]), json!({})] {
            assert_eq!(
                store.set("suppressAwdlWhileStreaming", invalid).unwrap(),
                json!(false)
            );
        }
        store
            .set("suppressAwdlWhileStreaming", json!(true))
            .unwrap();
        store.reset().unwrap();
        assert_eq!(store.all()["suppressAwdlWhileStreaming"], json!(false));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn flight_control_forwarding_defaults_on_and_persists_boolean_choices() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        assert_eq!(store.all()["forwardFlightControls"], json!(true));
        assert_eq!(
            store.set("forwardFlightControls", json!(false)).unwrap(),
            json!(false)
        );
        assert_eq!(
            SettingsStore::load(Some(directory.path().to_path_buf()))
                .unwrap()
                .all()["forwardFlightControls"],
            json!(false)
        );
        for invalid in [json!("false"), json!(0), json!(null), json!([]), json!({})] {
            assert_eq!(
                store.set("forwardFlightControls", invalid).unwrap(),
                json!(true)
            );
        }
        store.set("forwardFlightControls", json!(false)).unwrap();
        store.reset().unwrap();
        assert_eq!(store.all()["forwardFlightControls"], json!(true));
    }

    #[test]
    fn onboarding_requires_boolean_values() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-onboarding-types-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        for invalid in [json!("true"), json!(1), json!(null), json!([]), json!({})] {
            fs::write(
                directory.join("settings.json"),
                serde_json::to_vec(&json!({"onboardingCompleted": invalid})).unwrap(),
            )
            .unwrap();
            let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["onboardingCompleted"], json!(false));
            store.set("onboardingCompleted", json!(true)).unwrap();
            assert_eq!(
                store.set("onboardingCompleted", invalid).unwrap(),
                json!(false)
            );
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all()["onboardingCompleted"],
                json!(false)
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn queue_selector_preference_is_typed_persisted_and_resettable() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(store.all()["hideQueueSelector"], false);
        store.set("hideQueueSelector", json!(true)).unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(store.all()["hideQueueSelector"], true);
        for invalid in [json!("true"), json!(1), json!(null), json!([])] {
            assert_eq!(store.set("hideQueueSelector", invalid).unwrap(), false);
        }
        store.set("hideQueueSelector", json!(true)).unwrap();
        assert_eq!(store.reset().unwrap()["hideQueueSelector"], false);
    }

    #[test]
    fn background_stream_preferences_are_opt_in_and_persisted() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-background-stream-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        for key in ["muteWhenOutOfFocus", "backgroundStreamReminder"] {
            assert_eq!(store.all()[key], json!(false));
            store.set(key, json!(true)).unwrap();
        }
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        for key in ["muteWhenOutOfFocus", "backgroundStreamReminder"] {
            assert_eq!(store.all()[key], json!(true));
            for invalid in [json!("true"), json!(1), json!(null), json!([])] {
                assert_eq!(store.set(key, invalid).unwrap(), json!(false));
            }
        }
        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["muteWhenOutOfFocus"], json!(false));
        assert_eq!(store.all()["backgroundStreamReminder"], json!(false));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn ten_bit_warning_opt_out_is_typed_persisted_and_resettable() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-ten-bit-warning-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["suppressTenBitWarning"], json!(false));
        store.set("suppressTenBitWarning", json!(true)).unwrap();
        store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["suppressTenBitWarning"], json!(true));
        for invalid in [json!("true"), json!(1), json!(null), json!([])] {
            assert_eq!(
                store.set("suppressTenBitWarning", invalid).unwrap(),
                json!(false)
            );
        }
        store.set("suppressTenBitWarning", json!(true)).unwrap();
        assert_eq!(
            store.reset().unwrap()["suppressTenBitWarning"],
            json!(false)
        );
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["suppressTenBitWarning"],
            json!(false)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn onboarding_save_and_reset_failures_preserve_previous_state() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-onboarding-save-failure-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        for completed in [false, true] {
            store.set("onboardingCompleted", json!(completed)).unwrap();
            store.set("windowWidth", json!(1600)).unwrap();
            let original = store.all();
            let persisted = fs::read(directory.join("settings.json")).unwrap();
            fs::create_dir(directory.join("settings.json.tmp")).unwrap();
            assert!(store.set("onboardingCompleted", json!(!completed)).is_err());
            assert_eq!(store.all(), original);
            assert!(store.reset().is_err());
            assert_eq!(store.all(), original);
            assert_eq!(
                fs::read(directory.join("settings.json")).unwrap(),
                persisted
            );
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all(),
                original
            );
            fs::remove_dir(directory.join("settings.json.tmp")).unwrap();
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn onboarding_migration_save_failure_leaves_existing_file_intact() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            env::temp_dir().join(format!("opennow-onboarding-migration-failure-{unique}"));
        fs::create_dir_all(directory.join("settings.json.tmp")).unwrap();
        let persisted = br#"{"qtConsoleModePolicyVersion":1}"#;
        fs::write(directory.join("settings.json"), persisted).unwrap();
        assert!(SettingsStore::load(Some(directory.clone())).is_err());
        assert_eq!(
            fs::read(directory.join("settings.json")).unwrap(),
            persisted
        );
        fs::remove_dir(directory.join("settings.json.tmp")).unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["onboardingCompleted"],
            json!(true)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn shortcut_transaction_moves_chords_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        let applied = store
            .set_shortcuts(&json!({"shortcutToggleStats":"Ctrl+F11","shortcutScreenshot":""}))
            .unwrap();
        assert_eq!(applied["shortcutToggleStats"], json!("Ctrl+F11"));
        assert_eq!(applied["shortcutScreenshot"], json!(""));
        let reloaded = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(reloaded.all()["shortcutToggleStats"], json!("Ctrl+F11"));
        assert_eq!(reloaded.all()["shortcutScreenshot"], json!(""));

        let before = store.all();
        for rejected in [
            json!({"shortcutToggleFullscreen":"ctrl + f11"}),
            json!({"shortcutToggleFullscreen":"Ctrl+G"}),
            json!({"shortcutSaveClip":"Shift+F3"}),
            json!({"shortcutToggleStats":"F1","appTheme":"light"}),
            json!({"shortcutToggleStats":7}),
            json!({"shortcutToggleStats":"x".repeat(81)}),
            json!({}),
            json!([]),
        ] {
            assert!(store.set_shortcuts(&rejected).is_err(), "{rejected}");
            assert_eq!(store.all(), before, "{rejected} must not partially apply");
        }

        store.set("shortcutToggleRecording", json!("F8")).unwrap();
        store
            .set_shortcuts(&json!({"shortcutSaveClip":"Alt+F12"}))
            .expect("an existing duplicate must not block unrelated shortcut edits");
        assert!(
            store
                .set_shortcuts(&json!({"shortcutToggleRecording":"F8"}))
                .is_err()
        );

        let defaults = defaults();
        let reset = SHORTCUT_KEYS
            .iter()
            .map(|key| (key.to_string(), defaults[*key].clone()))
            .collect::<Map<_, _>>();
        store.set_shortcuts(&Value::Object(reset)).unwrap();
        for key in SHORTCUT_KEYS {
            assert_eq!(store.all()[key], defaults[key]);
        }
    }

    #[test]
    fn replay_is_opt_in_bounded_and_persisted() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-replay-settings-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["replayBufferEnabled"], json!(false));
        assert_eq!(store.all()["replayBufferSeconds"], json!(30));
        assert_eq!(store.all()["replayBufferMemoryMiB"], json!(256));
        assert_eq!(store.all()["shortcutToggleRecording"], json!("F12"));
        assert_eq!(store.all()["shortcutSaveClip"], json!("Ctrl+F12"));
        store.set("replayBufferEnabled", json!(true)).unwrap();
        store.set("replayBufferSeconds", json!(999)).unwrap();
        store.set("replayBufferMemoryMiB", json!(1)).unwrap();
        store.set("shortcutSaveClip", json!("Alt+F12")).unwrap();
        store.set("shortcutToggleRecording", json!("")).unwrap();
        let mut reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(reloaded.all()["replayBufferEnabled"], json!(true));
        assert_eq!(reloaded.all()["replayBufferSeconds"], json!(120));
        assert_eq!(reloaded.all()["replayBufferMemoryMiB"], json!(64));
        assert_eq!(reloaded.all()["shortcutSaveClip"], json!("Alt+F12"));
        assert_eq!(reloaded.all()["shortcutToggleRecording"], json!(""));
        reloaded.set("replayBufferSeconds", json!(-1)).unwrap();
        reloaded.set("replayBufferMemoryMiB", json!(9999)).unwrap();
        assert_eq!(reloaded.all()["replayBufferSeconds"], json!(15));
        assert_eq!(reloaded.all()["replayBufferMemoryMiB"], json!(512));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn microphone_is_opt_in_and_open_mode_survives_reload() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-microphone-policy-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        store
            .set("audioOutputDevice", json!("Selected headphones"))
            .unwrap();
        assert_eq!(store.all()["microphoneMode"], json!("disabled"));
        store
            .set("microphoneDeviceId", json!("old-device-id"))
            .unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["microphoneDeviceId"],
            json!("old-device-id")
        );
        assert_eq!(
            store
                .set("microphoneMode", json!("voice-activity"))
                .unwrap(),
            json!("voice-activity")
        );
        let mut reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(reloaded.all()["microphoneMode"], json!("voice-activity"));
        assert_eq!(reloaded.all()["microphoneDeviceId"], json!(""));
        assert_eq!(
            reloaded.all()["audioOutputDevice"],
            json!("Selected headphones")
        );
        assert_eq!(
            reloaded
                .set("microphoneMode", json!("push-to-talk"))
                .unwrap(),
            json!("disabled")
        );
        assert_eq!(
            reloaded.set("microphoneMode", json!("invalid")).unwrap(),
            json!("disabled")
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn automatic_bug_report_choice_starts_unset_and_rejects_unknown_values() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-bug-report-choice-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["automaticBugReports"], json!("unset"));
        assert_eq!(
            store.set("automaticBugReports", json!("disabled")).unwrap(),
            json!("disabled")
        );
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["automaticBugReports"],
            json!("disabled")
        );
        assert_eq!(
            store.set("automaticBugReports", json!("always")).unwrap(),
            json!("unset")
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn denied_crash_reports_migrate_to_disabled_usage_and_bug_reports() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for (legacy, choice, expected) in [
            ("denied", "unset", "disabled"),
            ("denied", "enabled", "enabled"),
            ("granted", "unset", "unset"),
        ] {
            let directory = env::temp_dir().join(format!(
                "opennow-consent-migration-{unique}-{legacy}-{choice}"
            ));
            fs::create_dir_all(&directory).unwrap();
            fs::write(
                directory.join("settings.json"),
                json!({"errorReportingConsent":legacy, "automaticBugReports":choice}).to_string(),
            )
            .unwrap();
            let store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["automaticBugReports"], json!(expected));
            fs::remove_dir_all(directory).unwrap();
        }
    }

    #[test]
    fn audio_output_device_is_persisted_and_validated() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-audio-settings-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["audioOutputDevice"], json!(""));
        let name = "USB Headphones – Audio";
        assert_eq!(
            store.set("audioOutputDevice", json!(name)).unwrap(),
            json!(name)
        );
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["audioOutputDevice"], json!(name));
        for invalid in [
            json!(42),
            json!(null),
            json!("speaker\0other"),
            json!("é".repeat(513)),
        ] {
            assert!(store.set("audioOutputDevice", invalid).is_err());
            assert_eq!(store.all()["audioOutputDevice"], json!(name));
        }
        store.set("audioOutputDevice", json!("")).unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["audioOutputDevice"],
            json!("")
        );
        let mut persisted: Value =
            serde_json::from_slice(&fs::read(directory.join("settings.json")).unwrap()).unwrap();
        persisted["audioOutputDevice"] = json!("bad\0device");
        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec(&persisted).unwrap(),
        )
        .unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["audioOutputDevice"],
            json!("")
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn theme_packs_and_accent_overrides_are_atomic_and_persisted() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-theme-policy-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        for pack in [
            "nocturne", "aurora", "kraft", "phosphor", "bone", "cobalt", "hibiscus", "chapel",
        ] {
            store.set("appAccentColor", json!("rose")).unwrap();
            assert_eq!(store.all()["themeAccentOverride"], json!(true));
            store.set("themePack", json!(pack)).unwrap();
            let mut loaded = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(loaded.all()["themePack"], json!(pack));
            assert_eq!(loaded.all()["themeAccentOverride"], json!(false));
            assert_eq!(
                loaded.all()["appTheme"],
                json!(if matches!(pack, "bone" | "cobalt") {
                    "light"
                } else {
                    "dark"
                })
            );
            loaded.set("appTheme", json!("auto")).unwrap();
            loaded.set("appAccentColor", json!("violet")).unwrap();
            store = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(store.all()["appTheme"], json!("auto"));
            assert_eq!(store.all()["themePack"], json!(pack));
            assert_eq!(store.all()["themeAccentOverride"], json!(true));
            assert_eq!(store.all()["appAccentColor"], json!("violet"));
        }
        let before = store.all();
        fs::create_dir(directory.join("settings.json.tmp")).unwrap();
        assert!(store.set("themePack", json!("bone")).is_err());
        assert_eq!(store.all(), before);
        fs::remove_dir(directory.join("settings.json.tmp")).unwrap();
        store.set("themeAccentOverride", json!(false)).unwrap();
        let before = store.all();
        fs::create_dir(directory.join("settings.json.tmp")).unwrap();
        assert!(store.set("appAccentColor", json!("green")).is_err());
        assert_eq!(store.all(), before);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn in_game_settings_persistence_survives_restart_and_resets() {
        let directory = tempfile::tempdir().unwrap();
        let load = || SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        let mut store = load();
        assert_eq!(store.all()["enablePersistingInGameSettings"], true);
        fs::write(directory.path().join("settings.json"), br#"{"fps":120}"#).unwrap();
        store = load();
        assert_eq!(store.all()["enablePersistingInGameSettings"], true);
        for enabled in [true, false, true] {
            store
                .set("enablePersistingInGameSettings", json!(enabled))
                .unwrap();
            store = load();
            assert_eq!(store.all()["enablePersistingInGameSettings"], enabled);
            store.set("fps", json!(120)).unwrap();
            store = load();
            assert_eq!(store.all()["enablePersistingInGameSettings"], enabled);
        }
        fs::create_dir(directory.path().join("settings.json.tmp")).unwrap();
        assert!(
            store
                .set("enablePersistingInGameSettings", json!(false))
                .is_err()
        );
        assert_eq!(store.all()["enablePersistingInGameSettings"], true);
        assert_eq!(load().all()["enablePersistingInGameSettings"], true);
        fs::remove_dir(directory.path().join("settings.json.tmp")).unwrap();
        store
            .set("enablePersistingInGameSettings", json!(false))
            .unwrap();
        store.reset().unwrap();
        assert_eq!(load().all()["enablePersistingInGameSettings"], true);
    }

    #[test]
    fn steam_big_picture_is_opt_in_and_persists_independently() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-big-picture-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["steamBigPictureMode"], false);
        store.set("launchInConsoleMode", json!(true)).unwrap();
        store.set("controllerMode", json!(true)).unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["steamBigPictureMode"], false);
        store.set("steamBigPictureMode", json!(true)).unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["steamBigPictureMode"], true);
        store.set("launchInConsoleMode", json!(false)).unwrap();
        store.set("controllerMode", json!(false)).unwrap();
        assert_eq!(store.all()["steamBigPictureMode"], true);
        store.set("steamBigPictureMode", json!(false)).unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["steamBigPictureMode"], false);
        store.set("steamBigPictureMode", json!(true)).unwrap();
        store.reset().unwrap();
        assert_eq!(store.all()["steamBigPictureMode"], false);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn start_as_last_used_account_persists_and_migrates_the_console_picker_toggle() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-account-picker-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["startAsLastUsedAccount"], false);
        assert!(store.all().get("consoleProfilePickerOnLaunch").is_none());
        store.set("startAsLastUsedAccount", json!(true)).unwrap();
        let loaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(loaded.all()["startAsLastUsedAccount"], true);
        fs::remove_dir_all(&directory).unwrap();

        for (legacy, expected) in [(false, true), (true, false)] {
            fs::create_dir_all(&directory).unwrap();
            fs::write(
                directory.join("settings.json"),
                json!({"onboardingCompleted":true,"consoleProfilePickerOnLaunch":legacy})
                    .to_string(),
            )
            .unwrap();
            let migrated = SettingsStore::load(Some(directory.clone())).unwrap();
            assert_eq!(migrated.all()["startAsLastUsedAccount"], expected);
            fs::remove_dir_all(&directory).unwrap();
        }
    }

    #[test]
    fn ui_sounds_default_enabled_and_persist_independently() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-ui-sounds-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["uiSoundsEnabled"], true);
        store.set("uiSoundsEnabled", json!(false)).unwrap();
        store.set("reducedMotion", json!(true)).unwrap();
        store.set("launchInConsoleMode", json!(true)).unwrap();
        let mut loaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(loaded.all()["uiSoundsEnabled"], false);
        assert_eq!(loaded.all()["reducedMotion"], true);
        loaded.reset().unwrap();
        assert_eq!(loaded.all()["uiSoundsEnabled"], true);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn game_collections_persist_and_survive_unrelated_changes() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-collections-persistence-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["gameCollections"], json!([]));
        let collections = json!([
            {"id":"stable-b", "name":"  Favorites  ", "gameIds":["game-b", "game-a"]},
            {"id":"stable-a", "name":"Favorites", "gameIds":["game-a"]},
            {"id":"empty", "name":"Empty", "gameIds":[]}
        ]);
        let mut expected = collections.clone();
        expected[0]["name"] = json!("Favorites");
        assert_eq!(
            store.set("gameCollections", collections.clone()).unwrap(),
            expected
        );
        store.set("fps", json!(120)).unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["gameCollections"], expected);
        let mut persisted: Value =
            serde_json::from_slice(&fs::read(directory.join("settings.json")).unwrap()).unwrap();
        persisted["gameCollections"] = collections;
        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec(&persisted).unwrap(),
        )
        .unwrap();
        let loaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(loaded.all()["gameCollections"], expected);
        expected[0]["name"] = json!("Renamed");
        store.set("gameCollections", expected.clone()).unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["gameCollections"],
            expected
        );
        assert_eq!(store.reset().unwrap()["gameCollections"], json!([]));
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["gameCollections"],
            json!([])
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn game_collections_reject_invalid_updates_without_data_loss() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-collections-invalid-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        let collection = json!({"id":"stable", "name":"Keep", "gameIds":["game-a"]});
        store
            .set("gameCollections", json!([collection.clone()]))
            .unwrap();
        let original = store.all();
        let persisted = fs::read(directory.join("settings.json")).unwrap();
        let mut invalid = vec![
            json!(null),
            json!({}),
            json!("wrong"),
            json!(true),
            json!([null]),
            json!([[]]),
            json!([collection.clone(), collection.clone()]),
            json!([{"id":"stable", "name":"Keep", "gameIds":[], "unexpected":true}]),
        ];
        for (key, values) in [
            (
                "id",
                vec![
                    json!(null),
                    json!(42),
                    json!(""),
                    json!(" \t"),
                    json!("x".repeat(129)),
                ],
            ),
            (
                "name",
                vec![
                    json!(null),
                    json!(false),
                    json!(""),
                    json!(" \n"),
                    json!("界".repeat(81)),
                ],
            ),
            (
                "gameIds",
                vec![
                    json!(null),
                    json!({}),
                    json!([null]),
                    json!([1]),
                    json!([""]),
                    json!([" \t"]),
                    json!(["x".repeat(129)]),
                    json!(["game-a", "game-a"]),
                    json!(
                        (0..10_001)
                            .map(|id| format!("game-{id}"))
                            .collect::<Vec<_>>()
                    ),
                ],
            ),
        ] {
            let mut missing = collection.clone();
            missing.as_object_mut().unwrap().remove(key);
            invalid.push(json!([missing]));
            for value in values {
                let mut malformed = collection.clone();
                malformed[key] = value;
                invalid.push(json!([malformed]));
            }
        }
        invalid.push(json!(
            (0..101)
                .map(|id| json!({"id":format!("collection-{id}"), "name":"Name", "gameIds":[]}))
                .collect::<Vec<_>>()
        ));
        for value in invalid {
            let error = store.set("gameCollections", value).unwrap_err();
            assert!(error.contains("gameCollections"), "{error}");
            assert_eq!(store.all(), original);
            assert_eq!(
                fs::read(directory.join("settings.json")).unwrap(),
                persisted
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn game_collections_accept_inclusive_unicode_and_count_bounds() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-collections-bounds-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        let mut collections = (0..100)
            .map(|id| json!({"id":format!("collection-{id}"), "name":"Same name", "gameIds":[]}))
            .collect::<Vec<_>>();
        let mut game_ids = (0..9_999)
            .map(|id| format!("game-{id}"))
            .collect::<Vec<_>>();
        game_ids.push("界".repeat(128));
        collections[0] = json!({"id":"界".repeat(128), "name":"界".repeat(80), "gameIds":game_ids});
        let expected = json!(collections);
        assert_eq!(
            store.set("gameCollections", expected.clone()).unwrap(),
            expected
        );
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["gameCollections"],
            expected
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn game_collections_save_and_reset_failures_restore_previous_values() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-collections-save-failure-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        store
            .set(
                "gameCollections",
                json!([{"id":"stable", "name":"Keep", "gameIds":["game-a"]}]),
            )
            .unwrap();
        let original = store.all();
        let persisted = fs::read(directory.join("settings.json")).unwrap();
        fs::create_dir(directory.join("settings.json.tmp")).unwrap();
        assert!(
            store
                .set("gameCollections", json!([]))
                .unwrap_err()
                .contains("Could not save settings")
        );
        assert_eq!(store.all(), original);
        assert!(
            store
                .reset()
                .unwrap_err()
                .contains("Could not reset settings")
        );
        assert_eq!(store.all(), original);
        assert_eq!(
            fs::read(directory.join("settings.json")).unwrap(),
            persisted
        );
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all(),
            original
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn game_collections_invalid_persisted_data_is_not_rewritten() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-collections-load-failure-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        for collections in [
            json!(null),
            json!([{"id":"stable", "name":"Keep", "gameIds":["game-a", "game-a"]}]),
        ] {
            let persisted = serde_json::to_vec(&json!({"gameCollections":collections})).unwrap();
            fs::write(directory.join("settings.json"), &persisted).unwrap();
            let error = SettingsStore::load(Some(directory.clone())).err().unwrap();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(error.to_string().contains("gameCollections"));
            assert_eq!(
                fs::read(directory.join("settings.json")).unwrap(),
                persisted
            );
            assert!(!directory.join("settings.json.bak").exists());
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn console_switching_is_opt_in_and_manual_desktop_survives_reload() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-console-policy-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec(&json!({
                "launchInConsoleMode": true,
                "switchToConsoleOnPad": true,
                "unrelatedLegacySetting": "preserve"
            }))
            .unwrap(),
        )
        .unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["switchToConsoleOnPad"], json!(false));
        assert_eq!(store.all()["launchInConsoleMode"], json!(true));
        store.set("switchToConsoleOnPad", json!(true)).unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(
            store.all()["switchToConsoleOnPad"],
            json!(true),
            "do not migrate a new opt-in twice"
        );
        // A failed atomic save must not change the in-memory policy either.
        let blocked_temporary = directory.join("settings.json.tmp");
        fs::create_dir(&blocked_temporary).unwrap();
        assert!(store.set("launchInConsoleMode", json!(false)).is_err());
        assert_eq!(store.all()["launchInConsoleMode"], json!(true));
        assert_eq!(store.all()["switchToConsoleOnPad"], json!(true));
        fs::remove_dir(blocked_temporary).unwrap();
        store.set("launchInConsoleMode", json!(false)).unwrap();
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["launchInConsoleMode"], json!(false));
        assert_eq!(store.all()["switchToConsoleOnPad"], json!(false));
        store.set("launchInConsoleMode", json!(true)).unwrap();
        assert_eq!(
            store.all()["switchToConsoleOnPad"],
            json!(false),
            "manual console is not automatic opt-in"
        );
        let persisted: Value =
            serde_json::from_slice(&fs::read(directory.join("settings.json")).unwrap()).unwrap();
        assert_eq!(persisted["unrelatedLegacySetting"], json!("preserve"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn hdr_opt_in_persists_but_runtime_output_capability_does_not() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-hdr-settings-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["enableHdr"], false);
        assert!(store.set("nativeHdrSupported", json!(true)).is_err());
        assert!(
            store
                .set(
                    "nativeHdrDisplay",
                    json!({"minimumNits":0.005,"maximumNits":620,
                        "maximumFullFrameNits":400,"redX":0.64,"redY":0.33,
                        "greenX":0.30,"greenY":0.60,"blueX":0.15,"blueY":0.06,
                        "whiteX":0.3127,"whiteY":0.329})
                )
                .is_err()
        );
        assert_eq!(store.set("enableHdr", json!(true)).unwrap(), true);
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["enableHdr"],
            true
        );
        let path = directory.join("settings.json");
        let mut persisted: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        persisted["nativeHdrSupported"] = json!(true);
        persisted["nativeHdrDisplay"] = json!({"minimumNits":0.005,"maximumNits":620,
            "maximumFullFrameNits":400,"redX":0.64,"redY":0.33,
            "greenX":0.30,"greenY":0.60,"blueX":0.15,"blueY":0.06,
            "whiteX":0.3127,"whiteY":0.329});
        fs::write(&path, serde_json::to_vec(&persisted).unwrap()).unwrap();
        let mut loaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert!(loaded.all().get("nativeHdrSupported").is_none());
        assert!(loaded.all().get("nativeHdrDisplay").is_none());
        loaded.set("enableHdr", json!(true)).unwrap();
        let persisted: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(persisted.get("nativeHdrSupported").is_none());
        assert!(persisted.get("nativeHdrDisplay").is_none());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn custom_background_preferences_are_bounded_and_persisted() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-background-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["desktopBackgroundImage"], json!(""));
        assert_eq!(store.all()["desktopBackgroundOpacity"], json!(30));
        assert_eq!(
            store.set("desktopBackground", json!("custom")).unwrap(),
            json!("custom")
        );

        let image = url::Url::from_file_path(directory.join("写真 #1.png"))
            .unwrap()
            .to_string();
        assert_eq!(
            store.set("desktopBackgroundImage", json!(image)).unwrap(),
            json!(image)
        );
        for (input, expected) in [
            (json!(-10), 0),
            (json!(110), 100),
            (json!(0), 0),
            (json!(65), 65),
            (json!(null), 30),
            (json!("50"), 30),
        ] {
            assert_eq!(
                store.set("desktopBackgroundOpacity", input).unwrap(),
                json!(expected)
            );
        }
        store.set("desktopBackgroundOpacity", json!(65)).unwrap();
        let reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(reloaded.all()["desktopBackground"], json!("custom"));
        assert_eq!(reloaded.all()["desktopBackgroundImage"], json!(image));
        assert_eq!(reloaded.all()["desktopBackgroundOpacity"], json!(65));

        for invalid in [
            "https://example.com/image.png",
            "qrc:/image.png",
            "relative.png",
            "file:///image.png?download=1",
            "file:///image.png#fragment",
        ] {
            assert_eq!(
                store.set("desktopBackgroundImage", json!(invalid)).unwrap(),
                json!("")
            );
        }
        assert_eq!(
            store
                .set("desktopBackgroundImage", json!("x".repeat(8193)))
                .unwrap(),
            json!("")
        );
        store.reset().unwrap();
        assert_eq!(store.all()["desktopBackground"], json!("art"));
        assert_eq!(store.all()["desktopBackgroundImage"], json!(""));
        assert_eq!(store.all()["desktopBackgroundOpacity"], json!(30));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn automatic_fullscreen_defaults_on_and_preserves_opt_out() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-fullscreen-settings-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["autoFullScreen"], json!(true));
        store.set("autoFullScreen", json!(false)).unwrap();
        let mut loaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(loaded.all()["autoFullScreen"], json!(false));
        loaded.reset().unwrap();
        assert_eq!(loaded.all()["autoFullScreen"], json!(true));
        fs::write(directory.join("settings.json"), r#"{"fps":60}"#).unwrap();
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["autoFullScreen"],
            json!(true)
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn windows_gpu_device_preference_roundtrips_and_resets() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-windows-gpu-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()[WINDOWS_GPU_DEVICE_ID], json!(""));

        let device_id = "é".repeat(MAXIMUM_WINDOWS_GPU_DEVICE_ID_BYTES / 2);
        assert_eq!(device_id.len(), MAXIMUM_WINDOWS_GPU_DEVICE_ID_BYTES);
        assert_eq!(
            store
                .set(WINDOWS_GPU_DEVICE_ID, json!(device_id.clone()))
                .unwrap(),
            json!(device_id)
        );
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()[WINDOWS_GPU_DEVICE_ID],
            json!(device_id)
        );

        let reset = store.reset().unwrap();
        assert_eq!(reset[WINDOWS_GPU_DEVICE_ID], json!(""));
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()[WINDOWS_GPU_DEVICE_ID],
            json!("")
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn windows_gpu_device_preference_rejects_invalid_set_values() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-windows-gpu-invalid-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        store
            .set(WINDOWS_GPU_DEVICE_ID, json!("valid-device"))
            .unwrap();

        for invalid in [
            json!(null),
            json!(false),
            json!(42),
            json!(["device"]),
            json!({"device":"id"}),
            json!("x".repeat(MAXIMUM_WINDOWS_GPU_DEVICE_ID_BYTES + 1)),
            json!("device\0id"),
        ] {
            assert!(store.set(WINDOWS_GPU_DEVICE_ID, invalid).is_err());
            assert_eq!(store.all()[WINDOWS_GPU_DEVICE_ID], json!("valid-device"));
        }
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()[WINDOWS_GPU_DEVICE_ID],
            json!("valid-device")
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn windows_gpu_device_preference_normalizes_invalid_saved_values() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-windows-gpu-saved-{unique}"));
        fs::create_dir_all(&directory).unwrap();

        for invalid in [
            json!(null),
            json!(123),
            json!("x".repeat(MAXIMUM_WINDOWS_GPU_DEVICE_ID_BYTES + 1)),
            json!("device\0id"),
        ] {
            fs::write(
                directory.join("settings.json"),
                serde_json::to_vec(&json!({"windowsGpuDeviceId":invalid})).unwrap(),
            )
            .unwrap();
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all()[WINDOWS_GPU_DEVICE_ID],
                json!("")
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn read_only_gpu_preference_load_never_migrates_or_renames_settings() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-windows-gpu-read-only-{unique}"));
        let path = directory.join("settings.json");
        fs::create_dir_all(&directory).unwrap();

        let legacy = br#"{"windowsGpuDeviceId":"legacy-device","mouseAcceleration":true,"gameCollections":[{"invalid":true}]}"#;
        fs::write(&path, legacy).unwrap();
        assert_eq!(
            SettingsStore::windows_gpu_device_id_read_only(Some(directory.clone())).unwrap(),
            "legacy-device"
        );
        assert_eq!(fs::read(&path).unwrap(), legacy);
        assert!(!directory.join("settings.json.bak").exists());
        assert!(!directory.join("settings.json.tmp").exists());

        let corrupt = b"{";
        fs::write(&path, corrupt).unwrap();
        assert_eq!(
            SettingsStore::windows_gpu_device_id_read_only(Some(directory.clone())).unwrap(),
            ""
        );
        assert_eq!(fs::read(&path).unwrap(), corrupt);
        assert!(!directory.join("settings.json.corrupt").exists());

        let oversized = vec![b' '; MAXIMUM_BOOTSTRAP_SETTINGS_BYTES as usize + 1];
        fs::write(&path, &oversized).unwrap();
        assert_eq!(
            SettingsStore::windows_gpu_device_id_read_only(Some(directory.clone())).unwrap(),
            ""
        );
        assert_eq!(fs::read(&path).unwrap(), oversized);
        assert!(!directory.join("settings.json.corrupt").exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn steam_deck_hardware_is_recognised_from_dmi() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dmi = env::temp_dir().join(format!("opennow-core-dmi-{unique}"));
        fs::create_dir_all(&dmi).unwrap();
        assert!(!is_steam_deck(&dmi));
        for (vendor, product, deck) in [
            ("Valve\n", "Jupiter\n", true),
            ("Valve\n", "Galileo\n", true),
            ("Valve\n", "Index\n", false),
            ("LENOVO\n", "Jupiter\n", false),
        ] {
            fs::write(dmi.join("board_vendor"), vendor).unwrap();
            fs::write(dmi.join("product_name"), product).unwrap();
            assert_eq!(is_steam_deck(&dmi), deck, "{vendor:?} {product:?}");
        }
        let _ = fs::remove_dir_all(dmi);
    }

    #[test]
    fn steam_deck_identity_turns_on_once_and_respects_opting_out() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-core-deck-identity-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        store.passthrough.remove(STEAM_DECK_IDENTITY_POLICY);
        store.set("identifyAsSteamDeck", json!(false)).unwrap();
        assert!(!store.apply_steam_deck_identity_default(false));
        assert_eq!(store.all()["identifyAsSteamDeck"], json!(false));
        assert!(store.apply_steam_deck_identity_default(true));
        assert_eq!(store.all()["identifyAsSteamDeck"], json!(true));
        store.save().unwrap();
        let mut reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(reloaded.all()["identifyAsSteamDeck"], json!(true));
        reloaded.set("identifyAsSteamDeck", json!(false)).unwrap();
        let mut reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert!(!reloaded.apply_steam_deck_identity_default(true));
        assert_eq!(reloaded.all()["identifyAsSteamDeck"], json!(false));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn persists_and_normalizes_settings() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-core-settings-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["launchInConsoleMode"], json!(false));
        assert_eq!(store.all()["transportMode"], json!("nvst"));
        assert_eq!(store.all()["desktopRailCollapsed"], json!(true));
        assert_eq!(store.all()["desktopSidebarHover"], json!(true));
        assert_eq!(store.all()["confirmQuitWhenIdle"], json!(true));
        assert_eq!(
            store.set("confirmQuitWhenIdle", json!(false)).unwrap(),
            json!(false)
        );
        assert_eq!(store.all()["desktopBackground"], json!("art"));
        assert_eq!(
            store.set("desktopBackground", json!("gradient")).unwrap(),
            json!("gradient")
        );
        assert_eq!(
            store.set("desktopBackground", json!("invalid")).unwrap(),
            json!("art")
        );
        assert_eq!(
            store.set("desktopSidebarHover", json!(false)).unwrap(),
            json!(false)
        );
        assert_eq!(store.all()["switchToConsoleOnPad"], json!(false));
        assert_eq!(store.all()["leaveConsoleOnPointer"], json!(true));
        assert_eq!(store.all()["shortcutToggleFullscreen"], json!("F11"));
        assert_eq!(store.all()["shortcutScreenshot"], json!("Ctrl+F11"));
        assert_eq!(store.all()["statsOverlayPosition"], json!("top-right"));
        for key in [
            "statsShowFps",
            "statsShowRegion",
            "statsShowPing",
            "statsShowBitrate",
            "statsShowJitter",
            "statsShowDrops",
            "statsShowPacketLoss",
            "statsShowDecode",
            "statsShowLatency",
            "statsShowVideo",
            "statsShowClock",
            "statsShowGraphs",
        ] {
            assert_eq!(store.all()[key], json!(true));
            assert_eq!(store.set(key, json!(false)).unwrap(), json!(false));
        }
        assert_eq!(
            store.set("statsOverlayScale", json!(99)).unwrap(),
            json!(1.5)
        );
        assert_eq!(
            store.set("statsOverlayOpacity", json!(0)).unwrap(),
            json!(40.0)
        );
        assert_eq!(store.set("desktopUiScale", json!(0)).unwrap(), json!(0.85));
        let preferences = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(preferences.all()["desktopSidebarHover"], json!(false));
        assert_eq!(preferences.all()["confirmQuitWhenIdle"], json!(false));
        assert_eq!(preferences.all()["statsShowFps"], json!(false));
        assert_eq!(preferences.all()["statsShowRegion"], json!(false));
        assert_eq!(preferences.all()["statsOverlayScale"], json!(1.5));
        assert_eq!(store.set("fps", json!(999)).unwrap(), json!(360));
        assert_eq!(store.set("fps", json!(360)).unwrap(), json!(360));
        assert_eq!(store.set("fps", json!(240)).unwrap(), json!(240));
        assert_eq!(store.set("maxBitrateMbps", json!(200)).unwrap(), json!(200));
        let low_bitrate = store.set("maxBitrateMbps", json!(0.22)).unwrap();
        assert!((low_bitrate.as_f64().unwrap() - 0.22).abs() < 0.001);
        let clamped_bitrate = store.set("maxBitrateMbps", json!(0.1)).unwrap();
        assert!((clamped_bitrate.as_f64().unwrap() - 0.22).abs() < 0.001);
        assert_eq!(store.set("maxBitrateMbps", json!(27)).unwrap(), json!(27));
        assert_eq!(store.set("maxBitrateMbps", json!(200)).unwrap(), json!(200));
        assert_eq!(
            store.set("launchInConsoleMode", json!(false)).unwrap(),
            json!(false)
        );
        assert_eq!(
            store.set("reducedMotion", json!(true)).unwrap(),
            json!(true)
        );
        assert_eq!(
            store.set("saveBandwidth", json!(true)).unwrap(),
            json!(true)
        );
        assert_eq!(
            store.set("saveBandwidth", json!("yes")).unwrap(),
            json!(false)
        );
        assert_eq!(
            store.set("saveBandwidth", json!(true)).unwrap(),
            json!(true)
        );
        let loaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(loaded.all()["fps"], json!(240));
        assert_eq!(loaded.all()["maxBitrateMbps"], json!(200));
        assert_eq!(loaded.all()["saveBandwidth"], json!(true));
        assert_eq!(loaded.all()["launchInConsoleMode"], json!(false));
        assert_eq!(loaded.all()["reducedMotion"], json!(true));
        assert!(store.set("notASetting", json!(true)).is_err());
        assert_eq!(store.set("codec", json!("invalid")).unwrap(), json!("auto"));
        assert_eq!(
            store.set("resolution", json!("3440x1440")).unwrap(),
            json!("3440x1440")
        );
        assert_eq!(
            store.set("resolution", json!("3640x1080")).unwrap(),
            json!("3640x1080")
        );
        assert_eq!(
            store.set("resolution", json!("99999x1")).unwrap(),
            json!("1920x1080")
        );
        assert_eq!(
            store.set("controllerMode", json!("yes")).unwrap(),
            json!(true)
        );
        assert_eq!(
            store.set("mouseSensitivity", json!(99)).unwrap(),
            json!(3.0)
        );
        assert_eq!(
            store
                .set("frameInterpolation", json!({"enabled":true,"factor":99}))
                .unwrap(),
            json!({"enabled":true,"factor":4,"quality":480})
        );
        assert_eq!(
            store.set("themePack", json!("chapel")).unwrap(),
            json!("chapel")
        );
        assert_eq!(
            store.set("themePack", json!("unknown")).unwrap(),
            json!("nocturne")
        );
        assert_eq!(store.set("appLanguage", json!("de")).unwrap(), json!("de"));
        assert_eq!(
            store.set("appLanguage", json!("unsupported")).unwrap(),
            json!("system")
        );
        assert!(store.set("sessionProxyEnabled", json!(true)).is_err());
        assert_eq!(
            store
                .set("sessionProxyUrl", json!("proxy.example:8080"))
                .unwrap(),
            json!("http://proxy.example:8080/")
        );
        assert_eq!(
            store.set("sessionProxyEnabled", json!(true)).unwrap(),
            json!(true)
        );
        assert_eq!(
            store
                .set(
                    "homeTileSizes",
                    json!({"game-a":"wide","game-b":"giant","":"square"}),
                )
                .unwrap(),
            json!({"game-a":"wide"})
        );
        assert_eq!(
            store
                .set("hiddenGameIds", json!(["game-a", "", "game-b"]))
                .unwrap(),
            json!(["game-a", "game-b"])
        );
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn frame_generation_accepts_known_factors_only() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-frame-generation-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();

        assert_eq!(store.all()["frameGeneration"], json!("off"));
        for factor in ["2x", "3x", "4x"] {
            assert_eq!(
                store.set("frameGeneration", json!(factor)).unwrap(),
                json!(factor)
            );
        }
        assert_eq!(
            store.set("frameGeneration", json!("5x")).unwrap(),
            json!("off")
        );
        assert_eq!(
            store.set("frameGeneration", json!(true)).unwrap(),
            json!("off")
        );
        assert_eq!(store.all()["frameGenerationTargetFps"], json!(0));
        assert_eq!(
            store.set("frameGenerationTargetFps", json!(240)).unwrap(),
            json!(240)
        );
        assert_eq!(
            store.set("frameGenerationTargetFps", json!(-5)).unwrap(),
            json!(0)
        );
        assert_eq!(
            store.set("frameGenerationTargetFps", json!(5000)).unwrap(),
            json!(1000)
        );
        assert_eq!(store.all()["frameGenerationDisplayHz"], json!(0));
        assert_eq!(
            store.set("frameGenerationDisplayHz", json!(239)).unwrap(),
            json!(239)
        );
        assert_eq!(
            store
                .set("frameGenerationDisplayHz", json!("fast"))
                .unwrap(),
            json!(0)
        );
        // Mode: off by default; a saved level without a mode means multiplier mode.
        store.set("frameGeneration", json!("off")).unwrap();
        store.set("frameGenerationMode", json!("off")).unwrap();
        assert_eq!(store.all()["frameGenerationMode"], json!("off"));
        assert_eq!(
            store.set("frameGenerationMode", json!("display")).unwrap(),
            json!("display")
        );
        assert_eq!(
            store.set("frameGenerationMode", json!("bogus")).unwrap(),
            json!("off")
        );
        store.set("frameGeneration", json!("2x")).unwrap();
        assert_eq!(store.all()["frameGenerationMode"], json!("multiplier"));
        store.set("frameGenerationMode", json!("target")).unwrap();
        assert_eq!(store.all()["frameGenerationMode"], json!("target"));

        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec(&json!({"frameGeneration": "invalid"})).unwrap(),
        )
        .unwrap();
        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["frameGeneration"], json!("off"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn frame_generation_profiles_are_typed_and_bounded() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-frame-generation-profiles-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()[FRAME_GENERATION_PROFILES], json!({}));

        let stored = store
            .set(
                FRAME_GENERATION_PROFILES,
                json!({
                    "motion|RTX|1920x1080|60": {
                        "engine": "motion", "gpu": "RTX", "width": 1920, "height": 1080, "fps": 60,
                        "refreshHz": 239.0, "p50Ms": 1.5, "p95Ms": 2.25, "maxMs": 4.0, "frames": 180,
                        "gpuTimed": true, "allowed": [4, 2, 2, 7, "x"], "testedAt": "2026-10-23T20:00:00Z",
                        "version": 1, "unexpected": "dropped"
                    },
                    "no-size": {"engine": "motion", "fps": 60},
                    "": {"width": 1920, "height": 1080},
                    "not-an-object": 3,
                    "clamped": {"width": 1920, "height": 1080, "fps": 9999, "p95Ms": -5, "refreshHz": 1e9}
                }),
            )
            .unwrap();
        let profiles = stored.as_object().unwrap();
        assert_eq!(profiles.len(), 2);
        let profile = &profiles["motion|RTX|1920x1080|60"];
        assert_eq!(profile["allowed"], json!([2, 4]));
        assert_eq!(profile["p95Ms"], json!(2.25));
        assert_eq!(profile["frames"], json!(180));
        assert_eq!(profile["engineMaxFactor"], json!(2));
        assert!(profile.get("unexpected").is_none());
        let clamped = &profiles["clamped"];
        assert_eq!(clamped["fps"], json!(360));
        assert_eq!(clamped["p95Ms"], json!(0.0));
        assert_eq!(clamped["refreshHz"], json!(1000.0));
        assert_eq!(clamped["allowed"], json!([]));

        let mut many = Map::new();
        for index in 0..100 {
            many.insert(
                format!("profile-{index:03}"),
                json!({"width": 1280, "height": 720, "fps": 60}),
            );
        }
        let stored = store
            .set(FRAME_GENERATION_PROFILES, Value::Object(many))
            .unwrap();
        assert_eq!(
            stored.as_object().unwrap().len(),
            MAXIMUM_FRAME_GENERATION_PROFILES
        );
        assert_eq!(
            store
                .set(FRAME_GENERATION_PROFILES, json!("invalid"))
                .unwrap(),
            json!({})
        );
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn upscaling_defaults_off_and_persists_only_supported_choices() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-upscaling-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["upscaling"], json!("off"));
        assert_eq!(
            store.set("upscaling", json!("metalfx")).unwrap(),
            json!("metalfx")
        );
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["upscaling"], json!("metalfx"));
        assert_eq!(store.set("upscaling", json!("off")).unwrap(), json!("off"));
        for invalid in [json!("unknown"), json!(true), json!(null)] {
            assert_eq!(store.set("upscaling", invalid).unwrap(), json!("off"));
        }
        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec(&json!({"upscaling": "invalid"})).unwrap(),
        )
        .unwrap();
        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["upscaling"], json!("off"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn fsr_upscaling_persists_without_changing_stream_or_metalfx_preferences() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-fsr-upscaling-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        let fps = store.all()["fps"].clone();
        let resolution = store.all()["resolution"].clone();
        store.set("upscalingDenoise", json!(7)).unwrap();
        assert_eq!(
            store.set("upscaling", json!("fsr1")).unwrap(),
            json!("fsr1")
        );
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["upscaling"], json!("fsr1"));
        assert_eq!(store.all()["fps"], fps);
        assert_eq!(store.all()["resolution"], resolution);
        assert_eq!(store.all()["upscalingDenoise"], json!(7));
        store.set("upscaling", json!("off")).unwrap();
        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["upscaling"], json!("off"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn upscaling_enhancement_defaults_bounds_and_persistence() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-upscaling-enhancement-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        for (key, maximum, fallback) in
            [("upscalingSharpness", 15, 10), ("upscalingDenoise", 20, 0)]
        {
            assert_eq!(store.all()[key], json!(fallback));
            assert_eq!(store.set(key, json!(-1)).unwrap(), json!(0));
            assert_eq!(store.set(key, json!(maximum + 1)).unwrap(), json!(maximum));
            for invalid in [json!("7"), json!(true), json!(null), json!(1.5)] {
                assert_eq!(store.set(key, invalid).unwrap(), json!(fallback));
            }
            assert_eq!(store.set(key, json!(7)).unwrap(), json!(7));
        }
        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["upscalingSharpness"], json!(7));
        assert_eq!(store.all()["upscalingDenoise"], json!(7));
        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec(&json!({"upscalingSharpness": 100, "upscalingDenoise": -2}))
                .unwrap(),
        )
        .unwrap();
        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["upscalingSharpness"], json!(15));
        assert_eq!(store.all()["upscalingDenoise"], json!(0));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn legacy_f10_f11_pair_migrates_to_native_f11_fullscreen() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-core-f11-migration-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("settings.json"),
            r#"{"shortcutToggleFullscreen":"F10","shortcutScreenshot":"F11"}"#,
        )
        .unwrap();

        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["shortcutToggleFullscreen"], json!("F11"));
        assert_eq!(store.all()["shortcutScreenshot"], json!("Ctrl+F11"));
        assert_eq!(store.all()["statsOverlayPosition"], json!("top-right"));

        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn existing_legacy_profile_wins_only_when_primary_is_absent() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("opennow-core-profile-{unique}"));
        let primary = root.join("OpenNOW");
        let legacy = root.join("legacy-opennow");

        fs::create_dir_all(&legacy).unwrap();
        assert_eq!(
            select_existing_data_dir(primary.clone(), [legacy.clone()]),
            legacy
        );

        fs::create_dir_all(&primary).unwrap();
        assert_eq!(select_existing_data_dir(primary.clone(), [legacy]), primary);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn historical_profile_spelling_respects_filesystem_case_sensitivity() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("opennow-core-profile-case-{unique}"));
        let primary = root.join("OpenNOW");
        let legacy = root.join("opennow");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("settings.json"), b"{}").unwrap();

        let expected = if primary.canonicalize().is_ok() {
            primary.clone()
        } else {
            legacy.clone()
        };
        let selected = select_existing_data_dir(primary, [legacy.clone()]);
        assert_eq!(selected, expected);
        assert_eq!(fs::read(selected.join("settings.json")).unwrap(), b"{}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn electron_settings_migrate_without_destroying_rollback_fields() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-core-legacy-settings-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec_pretty(&json!({
                "fps": 120,
                "mouseAcceleration": true,
                "transportMode": "webrtc",
                "sessionTimeRemainingDisplay": "both",
                "futureElectronSetting": {"enabled": true}
            }))
            .unwrap(),
        )
        .unwrap();

        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["fps"], json!(120));
        assert_eq!(store.all()["mouseAcceleration"], json!(100));
        assert_eq!(store.all()["transportMode"], json!("nvst"));
        assert_eq!(
            store.all()["showSessionTimeRemainingInStatsOverlay"],
            json!(true)
        );
        assert!(store.all().get("futureElectronSetting").is_none());
        store.set("codec", json!("h264")).unwrap();

        let persisted: Value =
            serde_json::from_slice(&fs::read(directory.join("settings.json")).unwrap()).unwrap();
        assert_eq!(persisted["futureElectronSetting"], json!({"enabled": true}));
        assert_eq!(persisted["transportMode"], json!("nvst"));
        assert_eq!(persisted["sessionTimeRemainingDisplay"], json!("both"));
        assert_eq!(persisted["mouseAcceleration"], json!(100));
        assert_eq!(persisted["codec"], json!("h264"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn every_legacy_transport_selector_normalizes_and_persists_as_nvst() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-core-transport-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();

        for legacy in [
            json!("webrtc"),
            json!("browser"),
            json!("auto"),
            json!(null),
        ] {
            assert_eq!(store.set("transportMode", legacy).unwrap(), json!("nvst"));
        }

        let persisted: Value =
            serde_json::from_slice(&fs::read(directory.join("settings.json")).unwrap()).unwrap();
        assert_eq!(persisted["transportMode"], json!("nvst"));
        fs::remove_dir_all(directory).unwrap();
    }
    #[test]
    fn controller_tuning_is_bounded_and_persisted() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-controller-tuning-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["swapControllerAB"], false);
        assert_eq!(store.set("swapControllerAB", json!(true)).unwrap(), true);
        assert_eq!(
            SettingsStore::load(Some(directory.clone())).unwrap().all()["swapControllerAB"],
            true
        );
        for (key, default, maximum) in [
            ("controllerLeftStickDeadzone", 5, 50),
            ("controllerRightStickDeadzone", 5, 50),
            ("controllerVibrationIntensity", 100, 100),
        ] {
            assert_eq!(store.all()[key], json!(default));
            assert_eq!(store.set(key, json!(-1)).unwrap(), json!(0));
            assert_eq!(store.set(key, json!(101)).unwrap(), json!(maximum));
            for invalid in [json!("bad"), json!(null), json!(false), json!(0.5)] {
                assert_eq!(store.set(key, invalid).unwrap(), json!(default));
            }
            store.set(key, json!(12)).unwrap();
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all()[key],
                json!(12)
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn controller_profiles_keep_optional_fields_and_fall_back_to_globals() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-controller-profiles-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["controllerProfiles"], json!({}));
        store.set("controllerLeftStickDeadzone", json!(9)).unwrap();
        let saved = store
            .set(
                "controllerProfiles",
                json!({
                    "serial:054c:0ce6:abc": {"name": "  DualSense  ", "leftStickDeadzone": 12, "lastSeen": 20},
                    "guid:030000005e040000e002000000006800": {"vibrationIntensity": 140, "rightStickDeadzone": -3},
                    "guid:only-a-name": {"name": "No tuning"},
                    "": {"leftStickDeadzone": 1},
                    "guid:bad": "not an object",
                    "guid:wrong-type": {"leftStickDeadzone": "high", "vibrationIntensity": 0.5},
                    "guid:mapped": {
                        "bindPaddle1": "pad:a", "bindPaddle2": "key:32", "bindMisc1": "pad a",
                        "bindMisc2": 7, "bindTouchpad": "", "bindPaddle3": "mouse:right:and:then:some:more:far:too:long",
                        "layout": "0b6f3f0e-4c1d-4d0a-9d55-2f1f6f0c7a11",
                        "gyroMode": "mouse", "gyroActivation": "misc5", "gyroSensitivity": 900,
                        "rightPadMode": "mouse", "rightPadSensitivity": 150, "unknown": "dropped"
                    }
                }),
            )
            .unwrap();
        assert_eq!(
            saved,
            json!({
                "serial:054c:0ce6:abc": {"name": "DualSense", "leftStickDeadzone": 12, "lastSeen": 20},
                "guid:030000005e040000e002000000006800": {"vibrationIntensity": 100, "rightStickDeadzone": 0, "lastSeen": 0},
                "guid:mapped": {
                    "bindPaddle1": "pad:a", "bindPaddle2": "key:32", "gyroMode": "mouse",
                    "gyroActivation": "misc5", "gyroSensitivity": 500, "rightPadMode": "mouse",
                    "rightPadSensitivity": 150, "layout": "0b6f3f0e-4c1d-4d0a-9d55-2f1f6f0c7a11",
                    "lastSeen": 0
                }
            })
        );
        let profile = &saved["serial:054c:0ce6:abc"];
        assert!(profile.get("rightStickDeadzone").is_none());
        assert!(profile.get("vibrationIntensity").is_none());
        assert_eq!(store.all()["controllerLeftStickDeadzone"], json!(9));
        assert_eq!(store.all()["controllerRightStickDeadzone"], json!(5));
        assert_eq!(store.all()["controllerVibrationIntensity"], json!(100));
        let reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(reloaded.all()["controllerProfiles"], saved);
        for invalid in [json!(null), json!([]), json!("profiles"), json!(7)] {
            assert_eq!(store.set("controllerProfiles", invalid).unwrap(), json!({}));
        }
        assert_eq!(store.all()["controllerLeftStickDeadzone"], json!(9));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn steam_input_tuning_is_bounded_and_persisted() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-steam-input-tuning-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        for (key, minimum, maximum, default) in [
            ("steamInputTrackpadMouse", 10, 500, 100),
            ("steamInputStickMouse", 10, 500, 100),
            ("steamInputGyro", 10, 500, 100),
            ("steamInputScroll", 10, 500, 100),
            ("steamInputFlickTurn", 500, 20_000, 4_000),
        ] {
            assert_eq!(store.all()[key], json!(default));
            assert_eq!(store.set(key, json!(0)).unwrap(), json!(minimum));
            assert_eq!(store.set(key, json!(1_000_000)).unwrap(), json!(maximum));
            for invalid in [json!("fast"), json!(null), json!(true), json!(1.5)] {
                assert_eq!(store.set(key, invalid).unwrap(), json!(default));
            }
            store.set(key, json!(minimum + 10)).unwrap();
            assert_eq!(
                SettingsStore::load(Some(directory.clone())).unwrap().all()[key],
                json!(minimum + 10)
            );
        }
        assert_eq!(store.reset().unwrap()["steamInputFlickTurn"], json!(4_000));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn controller_profiles_keep_bounded_per_game_layouts() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-controller-game-layouts-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        let long_key = "g".repeat(MAXIMUM_CONTROLLER_GAME_KEY_CHARS + 1);
        let longest_key = "g".repeat(MAXIMUM_CONTROLLER_GAME_KEY_CHARS);
        let saved = store
            .set(
                "controllerProfiles",
                json!({
                    "guid:steam": {
                        "layout": "general-layout",
                        "gameLayouts": {
                            "  Cyberpunk 2077 ": "0b6f3f0e-4c1d-4d0a-9d55-2f1f6f0c7a11",
                            "portal 2": "",
                            "   ": "empty-key",
                            "bad value": "has spaces",
                            "too long value": "x".repeat(MAXIMUM_CONTROLLER_PROFILE_MAPPING_CHARS + 1),
                            "not a string": 7,
                            (long_key.as_str()): "dropped",
                            (longest_key.as_str()): "kept"
                        },
                        "unknown": "dropped"
                    },
                    "guid:only-games": {"gameLayouts": {"Hades": "hades-layout"}},
                    "guid:nothing-valid": {"gameLayouts": {"": "x", "a": null}},
                    "guid:wrong-type": {"gameLayouts": ["Hades"]}
                }),
            )
            .unwrap();
        assert_eq!(
            saved,
            json!({
                "guid:steam": {
                    "layout": "general-layout",
                    "gameLayouts": {
                        "cyberpunk 2077": "0b6f3f0e-4c1d-4d0a-9d55-2f1f6f0c7a11",
                        "portal 2": "",
                        (longest_key.as_str()): "kept"
                    },
                    "lastSeen": 0
                },
                "guid:only-games": {"gameLayouts": {"hades": "hades-layout"}, "lastSeen": 0}
            })
        );
        let reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(reloaded.all()["controllerProfiles"], saved);

        let many: Map<String, Value> = (0..MAXIMUM_CONTROLLER_GAME_LAYOUTS + 10)
            .map(|index| (format!("game {index:03}"), json!("layout")))
            .collect();
        let saved = store
            .set(
                "controllerProfiles",
                json!({"guid:many": {"gameLayouts": Value::Object(many)}}),
            )
            .unwrap();
        let kept = saved["guid:many"]["gameLayouts"].as_object().unwrap();
        assert_eq!(kept.len(), MAXIMUM_CONTROLLER_GAME_LAYOUTS);
        assert!(kept.contains_key("game 000"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn controller_profiles_are_bounded_by_most_recent_use() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-controller-profile-cap-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        let profiles: Map<String, Value> = (0..40)
            .map(|index| {
                (
                    format!("guid:{index:02}"),
                    json!({"leftStickDeadzone": 10, "lastSeen": index}),
                )
            })
            .collect();
        let long_key = "k".repeat(MAXIMUM_CONTROLLER_PROFILE_KEY_CHARS + 1);
        let mut with_long_key = profiles.clone();
        with_long_key.insert(
            long_key.clone(),
            json!({"leftStickDeadzone": 1, "lastSeen": 99}),
        );
        let saved = store
            .set("controllerProfiles", Value::Object(with_long_key))
            .unwrap();
        let saved = saved.as_object().unwrap();
        assert_eq!(saved.len(), MAXIMUM_CONTROLLER_PROFILES);
        assert!(!saved.contains_key(&long_key));
        assert!(saved.contains_key("guid:39"));
        assert!(saved.contains_key("guid:08"));
        assert!(!saved.contains_key("guid:07"));
        let mut persisted: Value =
            serde_json::from_slice(&fs::read(directory.join("settings.json")).unwrap()).unwrap();
        persisted["controllerProfiles"] = Value::Object(profiles);
        fs::write(
            directory.join("settings.json"),
            serde_json::to_vec(&persisted).unwrap(),
        )
        .unwrap();
        let loaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(
            loaded.all()["controllerProfiles"]
                .as_object()
                .unwrap()
                .len(),
            MAXIMUM_CONTROLLER_PROFILES
        );
        assert_eq!(store.reset().unwrap()["controllerProfiles"], json!({}));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn settings_saved_before_controller_profiles_load_with_empty_profiles() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-controller-profile-legacy-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("settings.json"),
            br#"{"controllerLeftStickDeadzone":17,"controllerVibrationIntensity":40}"#,
        )
        .unwrap();
        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["controllerLeftStickDeadzone"], json!(17));
        assert_eq!(store.all()["controllerVibrationIntensity"], json!(40));
        assert_eq!(store.all()["controllerProfiles"], json!({}));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn incompatible_saved_codec_color_combo_heals_to_auto_on_first_launch() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-codec-color-heal-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("settings.json"),
            r#"{"codec":"av1","fallbackCodec":"h264","colorQuality":"10bit_444"}"#,
        )
        .unwrap();

        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["colorQuality"], json!("10bit_444"));
        assert_eq!(store.all()["codec"], json!("auto"));
        assert_eq!(store.all()["fallbackCodec"], json!("auto"));

        // The repair persists so the next launch starts from a valid profile.
        let reloaded = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(reloaded.all()["codec"], json!("auto"));
        assert_eq!(reloaded.all()["fallbackCodec"], json!("auto"));
        assert_eq!(reloaded.all()["colorQuality"], json!("10bit_444"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn compatible_saved_codec_color_combo_survives_reload_unchanged() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-codec-color-keep-{unique}"));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("settings.json"),
            r#"{"codec":"h265","fallbackCodec":"auto","colorQuality":"10bit_444"}"#,
        )
        .unwrap();

        let store = SettingsStore::load(Some(directory.clone())).unwrap();
        assert_eq!(store.all()["codec"], json!("h265"));
        assert_eq!(store.all()["fallbackCodec"], json!("auto"));
        assert_eq!(store.all()["colorQuality"], json!("10bit_444"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn color_change_heals_an_incompatible_explicit_codec() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-color-change-heal-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        store.set("codec", json!("av1")).unwrap();
        store.set("colorQuality", json!("10bit_444")).unwrap();
        assert_eq!(store.all()["colorQuality"], json!("10bit_444"));
        assert_eq!(store.all()["codec"], json!("auto"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn explicit_codec_selection_rejects_color_incompatible_values() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = env::temp_dir().join(format!("opennow-codec-reject-{unique}"));
        let mut store = SettingsStore::load(Some(directory.clone())).unwrap();
        store.set("colorQuality", json!("10bit_444")).unwrap();
        for codec in ["av1", "h264"] {
            let error = store.set("codec", json!(codec)).unwrap_err();
            assert!(error.contains(codec), "{error}");
            assert_eq!(store.all()["codec"], json!("auto"));
        }
        for codec in ["auto", "h265"] {
            store.set("codec", json!(codec)).unwrap();
            assert_eq!(store.all()["codec"], json!(codec));
        }
        let error = store.set("fallbackCodec", json!("h264")).unwrap_err();
        assert!(error.contains("h264"), "{error}");
        store.set("colorQuality", json!("8bit_420")).unwrap();
        store.set("codec", json!("h264")).unwrap();
        store.set("fallbackCodec", json!("h264")).unwrap();
        assert_eq!(store.all()["codec"], json!("h264"));
        assert_eq!(store.all()["fallbackCodec"], json!("h264"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn game_stream_overrides_default_to_empty_and_keep_valid_fields() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(store.all()[GAME_STREAM_OVERRIDES], json!({}));
        let saved = json!({
            "game-one":{"resolution":"2560x1440","fps":120,"maxBitrateMbps":45.5},
            "game-two":{"maxBitrateMbps":0}
        });
        assert_eq!(
            store.set(GAME_STREAM_OVERRIDES, saved).unwrap(),
            json!({
                "game-one":{"resolution":"2560x1440","fps":120,"maxBitrateMbps":45.5},
                "game-two":{"maxBitrateMbps":0.22}
            })
        );
        let reloaded = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(
            reloaded.all()[GAME_STREAM_OVERRIDES],
            store.all()[GAME_STREAM_OVERRIDES]
        );
        assert_eq!(
            store.set(GAME_STREAM_OVERRIDES, json!([])).unwrap(),
            json!({})
        );
    }

    #[test]
    fn game_stream_overrides_drop_invalid_fields_and_empty_entries() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        let long_key = "g".repeat(MAXIMUM_GAME_STREAM_OVERRIDE_KEY_CHARS + 1);
        let mut overrides = json!({
            " padded ":{"fps":500, "codec":"h264", "resolution":"641x480"},
            "clamped":{"fps":10, "maxBitrateMbps":999},
            "invalid":{"resolution":"1920x1080x2", "fps":60.5, "maxBitrateMbps":"fast"},
            "unknown-only":{"codec":"h265", "enableHdr":true},
            "not-an-object":"2560x1440",
            "":{"fps":60},
            "   ":{"fps":60}
        });
        overrides[long_key] = json!({"fps":60});
        assert_eq!(
            store.set(GAME_STREAM_OVERRIDES, overrides).unwrap(),
            json!({
                "padded":{"fps":360},
                "clamped":{"fps":30, "maxBitrateMbps":200}
            })
        );
        // The global fps is unchanged by an override value and stays on its own default.
        assert_eq!(store.all()["fps"], json!(60));
    }

    #[test]
    fn game_stream_overrides_are_bounded_in_key_order() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        let overrides: Map<String, Value> = (0..MAXIMUM_GAME_STREAM_OVERRIDES + 5)
            .map(|index| (format!("game-{index:05}"), json!({"fps":120})))
            .collect();
        let applied = store
            .set(GAME_STREAM_OVERRIDES, Value::Object(overrides))
            .unwrap();
        let applied = applied.as_object().unwrap();
        assert_eq!(applied.len(), MAXIMUM_GAME_STREAM_OVERRIDES);
        assert!(applied.contains_key("game-00000"));
        assert!(applied.contains_key(&format!("game-{:05}", MAXIMUM_GAME_STREAM_OVERRIDES - 1)));
        assert!(!applied.contains_key(&format!("game-{:05}", MAXIMUM_GAME_STREAM_OVERRIDES)));
    }

    #[test]
    fn settings_saved_before_game_stream_overrides_load_unchanged_without_a_rewrite() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let saved = br#"{"onboardingCompleted":true,"qtConsoleModePolicyVersion":1,"resolution":"2560x1440","fps":120,"maxBitrateMbps":50}"#;
        fs::write(&path, saved).unwrap();
        let store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(store.all()["resolution"], json!("2560x1440"));
        assert_eq!(store.all()["fps"], json!(120));
        assert_eq!(store.all()["maxBitrateMbps"], json!(50));
        assert_eq!(store.all()[GAME_STREAM_OVERRIDES], json!({}));
        assert_eq!(fs::read(&path).unwrap(), saved.to_vec());
        assert!(!directory.path().join("settings.json.bak").exists());

        // An override written by a newer build survives a malformed entry next to it.
        fs::write(
            &path,
            br#"{"onboardingCompleted":true,"qtConsoleModePolicyVersion":1,"gameStreamOverrides":{"game":{"fps":90},"broken":7}}"#,
        )
        .unwrap();
        let store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(
            store.all()[GAME_STREAM_OVERRIDES],
            json!({"game":{"fps":90}})
        );
    }

    #[test]
    fn reset_clears_game_stream_overrides_unless_kept() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        let overrides = json!({"game":{"resolution":"3840x2160"}});
        store.set(GAME_STREAM_OVERRIDES, overrides.clone()).unwrap();
        store.set("resolution", json!("2560x1440")).unwrap();
        let reset = store.reset_with(true).unwrap();
        assert_eq!(reset["resolution"], json!("1920x1080"));
        assert_eq!(reset[GAME_STREAM_OVERRIDES], overrides);
        assert_eq!(store.reset().unwrap()[GAME_STREAM_OVERRIDES], json!({}));
        let reloaded = SettingsStore::load(Some(directory.path().to_owned())).unwrap();
        assert_eq!(reloaded.all()[GAME_STREAM_OVERRIDES], json!({}));
    }

    #[test]
    fn effective_stream_settings_overlay_only_the_games_own_fields() {
        let global = json!({
            "resolution":"1920x1080", "fps":60, "maxBitrateMbps":75, "codec":"h265",
            "gameStreamOverrides":{
                "game":{"resolution":"2560x1440", "fps":120},
                "other":{"maxBitrateMbps":20}
            }
        });
        let game = effective_stream_settings(&global, Some(" game "));
        assert_eq!(
            game,
            json!({"resolution":"2560x1440", "fps":120, "maxBitrateMbps":75, "codec":"h265"})
        );
        let other = effective_stream_settings(&global, Some("other"));
        assert_eq!(other["maxBitrateMbps"], json!(20));
        assert_eq!(other["resolution"], json!("1920x1080"));
        let defaults =
            json!({"resolution":"1920x1080", "fps":60, "maxBitrateMbps":75, "codec":"h265"});
        for id in [None, Some(""), Some("unknown")] {
            assert_eq!(effective_stream_settings(&global, id), defaults, "{id:?}");
        }
    }

    #[test]
    fn prepared_stream_settings_use_the_owned_games_overrides_then_the_session_bitrate() {
        let global = json!({
            "maxBitrateMbps":75, "fps":60,
            "gameStreamOverrides":{"game":{"maxBitrateMbps":30}}
        });
        let owned = |extra: Value| {
            let mut params = json!({"session":{"sessionId":"seat","catalogAppId":"game"}});
            if let Some(extra) = extra.as_object() {
                for (key, value) in extra {
                    params[key] = value.clone();
                }
            }
            params
        };
        assert_eq!(
            prepared_stream_settings(&global, &owned(json!({}))).unwrap()["maxBitrateMbps"],
            json!(30)
        );
        assert_eq!(
            prepared_stream_settings(&global, &owned(json!({"sessionMaxBitrateMbps":null})))
                .unwrap()["maxBitrateMbps"],
            json!(30)
        );
        assert_eq!(
            prepared_stream_settings(&global, &owned(json!({"sessionMaxBitrateMbps":12.345})))
                .unwrap()["maxBitrateMbps"],
            json!(12.35)
        );
        assert_eq!(
            prepared_stream_settings(&global, &owned(json!({"sessionMaxBitrateMbps":900})))
                .unwrap()["maxBitrateMbps"],
            json!(200)
        );
        assert!(
            prepared_stream_settings(&global, &owned(json!({"sessionMaxBitrateMbps":"fast"})))
                .is_err()
        );
        assert_eq!(
            prepared_stream_settings(&global, &owned(json!({"sessionCodec":"av1"}))).unwrap()["codec"],
            json!("av1")
        );
        for codec in [json!("vp9"), json!(1)] {
            assert!(
                prepared_stream_settings(&global, &owned(json!({"sessionCodec":codec}))).is_err()
            );
        }
        // A session the core did not create carries no catalogAppId and uses the globals.
        let unowned = json!({"session":{"sessionId":"seat","catalogAppId":null}});
        assert_eq!(
            prepared_stream_settings(&global, &unowned).unwrap()["maxBitrateMbps"],
            json!(75)
        );
    }
}
