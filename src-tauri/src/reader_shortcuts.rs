use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{menu::MenuItem, AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::window_modes::run_hide_action;

const DEFAULT_SETTINGS: &str = include_str!("../../src/defaultShortcuts.json");

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
enum Action {
    ImportBooks,
    SearchLibrary,
    OpenSettings,
    AddBookmark,
    ToggleImmersive,
    ToggleCompact,
    Previous,
    Next,
    ResizeNarrower,
    ResizeWider,
    ExitMode,
    TemporaryHide,
    TogglePermanentHide,
    Quit,
}

const ACTIONS: [Action; 14] = [
    Action::ImportBooks,
    Action::SearchLibrary,
    Action::OpenSettings,
    Action::AddBookmark,
    Action::ToggleImmersive,
    Action::ToggleCompact,
    Action::Previous,
    Action::Next,
    Action::ResizeNarrower,
    Action::ResizeWider,
    Action::ExitMode,
    Action::TemporaryHide,
    Action::TogglePermanentHide,
    Action::Quit,
];

const HIDE_ACTIONS: [(Action, &str); 2] = [
    (Action::TemporaryHide, "临时隐藏"),
    (Action::TogglePermanentHide, "永久隐藏"),
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Modifier {
    Alt,
    Control,
    Meta,
    Shift,
}

impl Modifier {
    fn accelerator(self) -> &'static str {
        match self {
            Self::Alt => "Alt",
            Self::Control => "Ctrl",
            Self::Meta => "Cmd",
            Self::Shift => "Shift",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    modifier: Option<Modifier>,
    key: String,
}

impl Binding {
    fn accelerator(&self) -> String {
        match self.modifier {
            Some(modifier) => format!("{}+{}", modifier.accelerator(), self.key),
            None => self.key.clone(),
        }
    }

    fn validate(&self) -> Result<(), String> {
        let function_key = matches!(
            self.key.as_str(),
            "F1" | "F2" | "F3" | "F4" | "F5" | "F6" | "F7" | "F8" | "F9" | "F10" | "F11" | "F12"
        );
        let letter = self
            .key
            .strip_prefix("Key")
            .is_some_and(|key| matches!(key.as_bytes(), [b'A'..=b'Z']));
        let digit = self
            .key
            .strip_prefix("Digit")
            .is_some_and(|key| matches!(key.as_bytes(), [b'0'..=b'9']));
        let special_key = matches!(
            self.key.as_str(),
            "ArrowLeft"
                | "ArrowRight"
                | "ArrowUp"
                | "ArrowDown"
                | "Comma"
                | "Period"
                | "Slash"
                | "Semicolon"
                | "Quote"
                | "BracketLeft"
                | "BracketRight"
                | "Backslash"
                | "Backquote"
                | "Minus"
                | "Equal"
                | "Escape"
                | "Backspace"
                | "Space"
                | "Enter"
                | "Tab"
                | "Delete"
                | "Home"
                | "End"
                | "PageUp"
                | "PageDown"
                | "Insert"
        );
        if function_key || letter || digit || special_key {
            return Ok(());
        }
        Err("该按键不可用。请选择一个键，或使用一个修饰键加一个键。".into())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShortcutSettings {
    shortcuts: BTreeMap<Action, Binding>,
    temporary_hide_seconds: u32,
}

impl ShortcutSettings {
    fn defaults() -> Self {
        let settings: Self =
            serde_json::from_str(DEFAULT_SETTINGS).expect("默认快捷键设置格式无效");
        settings.validate().expect("默认快捷键设置无效");
        settings
    }

    fn validate(&self) -> Result<(), String> {
        if !(1..=3600).contains(&self.temporary_hide_seconds) {
            return Err("临时隐藏时长须为 1–3600 秒的整数。".into());
        }
        let mut used = HashSet::new();
        for action in ACTIONS {
            let binding = self.shortcuts.get(&action).ok_or("快捷键设置不完整。")?;
            binding.validate()?;
            if !used.insert(binding) {
                return Err("同一个快捷键只能分配给一个操作。".into());
            }
        }
        Ok(())
    }
}

pub(crate) struct QuitMenu(pub(crate) MenuItem<tauri::Wry>);

struct ShortcutStateData {
    settings: ShortcutSettings,
    compact: bool,
    editor_active: bool,
    registered: Vec<Shortcut>,
}

pub(crate) struct ReaderShortcuts {
    path: PathBuf,
    state: Mutex<ShortcutStateData>,
}

impl ReaderShortcuts {
    pub(crate) fn open(path: PathBuf) -> Self {
        let settings = fs::read(&path)
            .ok()
            .and_then(|text| serde_json::from_slice::<ShortcutSettings>(&text).ok())
            .filter(|settings| settings.validate().is_ok())
            .unwrap_or_else(ShortcutSettings::defaults);
        Self {
            path,
            state: Mutex::new(ShortcutStateData {
                settings,
                compact: false,
                editor_active: false,
                registered: Vec::new(),
            }),
        }
    }

    pub(crate) fn install_quit_binding(&self, app: &AppHandle) -> Result<(), String> {
        let state = self.state.lock().map_err(|_| "无法读取快捷键设置。")?;
        set_quit_binding(app, Some(&state.settings))
    }
}

fn set_quit_binding(app: &AppHandle, settings: Option<&ShortcutSettings>) -> Result<(), String> {
    if let Some(item) = app.try_state::<QuitMenu>() {
        item.0
            .set_accelerator(
                settings
                    .map(|settings| &settings.shortcuts[&Action::Quit])
                    .filter(|binding| binding.modifier.is_some())
                    .map(Binding::accelerator),
            )
            .map_err(|error| format!("无法设置退出快捷键：{error}"))?;
    }
    Ok(())
}

fn write_settings(path: &Path, settings: &ShortcutSettings) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = parent.join(format!(".shortcuts-{}-{timestamp}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, settings)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

async fn on_shortcuts<T, F>(app: AppHandle, operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle, &ReaderShortcuts) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let shortcuts = app.state::<ReaderShortcuts>();
        operation(&app, &shortcuts)
    })
    .await
    .map_err(|error| format!("快捷键操作失败：{error}"))?
}

#[tauri::command]
pub async fn get_shortcut_settings(app: AppHandle) -> Result<ShortcutSettings, String> {
    on_shortcuts(app, |_, shortcuts| {
        shortcuts
            .state
            .lock()
            .map(|state| state.settings.clone())
            .map_err(|_| "无法读取快捷键设置。".into())
    })
    .await
}

#[tauri::command]
pub async fn set_shortcut_settings(
    app: AppHandle,
    settings: ShortcutSettings,
) -> Result<ShortcutSettings, String> {
    settings.validate()?;
    on_shortcuts(app, move |app, shortcuts| {
        let mut state = shortcuts.state.lock().map_err(|_| "无法保存快捷键设置。")?;
        if state.compact {
            return Err("请先退出摸鱼模式，再保存快捷键。".into());
        }
        for (action, label) in HIDE_ACTIONS {
            let binding = &settings.shortcuts[&action];
            if binding == &state.settings.shortcuts[&action] {
                continue;
            }
            let accelerator = binding.accelerator();
            let key = accelerator
                .parse::<Shortcut>()
                .map_err(|_| format!("系统无法识别「{label}」的快捷键 {accelerator}。"))?;
            app.global_shortcut().register(key).map_err(|_| {
                format!(
                    "无法注册「{label}」的快捷键 {accelerator}。请更换受系统或其他应用占用的按键。"
                )
            })?;
            if let Err(error) = app.global_shortcut().unregister(key) {
                state.registered.push(key);
                return Err(format!("无法释放快捷键 {accelerator}：{error}"));
            }
        }
        if !state.editor_active {
            set_quit_binding(app, Some(&settings))?;
        }
        if let Err(error) = write_settings(&shortcuts.path, &settings) {
            if !state.editor_active {
                let _ = set_quit_binding(app, Some(&state.settings));
            }
            return Err(format!("无法保存快捷键设置：{error}"));
        }
        state.settings = settings.clone();
        Ok(settings)
    })
    .await
}

#[tauri::command]
pub async fn set_shortcut_editor_active(app: AppHandle, active: bool) -> Result<(), String> {
    on_shortcuts(app, move |app, shortcuts| {
        let mut state = shortcuts.state.lock().map_err(|_| "无法打开快捷键设置。")?;
        set_quit_binding(app, (!active).then_some(&state.settings))?;
        state.editor_active = active;
        Ok(())
    })
    .await
}

impl ShortcutStateData {
    fn unregister(&mut self, app: &AppHandle) {
        self.registered.retain(|key| {
            if let Err(error) = app.global_shortcut().unregister(*key) {
                eprintln!("无法取消已注册的摸鱼模式快捷键：{error}");
                true
            } else {
                false
            }
        });
        self.compact = false;
    }

    fn register(&mut self, app: &AppHandle) -> Result<(), String> {
        self.unregister(app);
        if !self.registered.is_empty() {
            return Err("上次使用的隐藏快捷键尚未释放，请重新启动纸间书架后重试。".into());
        }
        for (action, label) in HIDE_ACTIONS {
            let accelerator = self.settings.shortcuts[&action].accelerator();
            let Ok(key) = accelerator.parse::<Shortcut>() else {
                self.unregister(app);
                return Err(format!("系统无法识别「{label}」的快捷键 {accelerator}。"));
            };
            let seconds = self.settings.temporary_hide_seconds;
            let permanent = action == Action::TogglePermanentHide;
            let pressed = AtomicBool::new(false);
            let result = app
                .global_shortcut()
                .on_shortcut(key, move |app, _, event| match event.state {
                    ShortcutState::Pressed if !pressed.swap(true, Ordering::Relaxed) => {
                        if let Some(window) = app.get_webview_window("main") {
                            run_hide_action(window, permanent, seconds);
                        }
                    }
                    ShortcutState::Released => pressed.store(false, Ordering::Relaxed),
                    _ => {}
                });
            if result.is_err() {
                self.unregister(app);
                return Err(format!(
                    "无法注册「{label}」快捷键 {accelerator}。请在快捷键设置中更换受系统或其他应用占用的按键。"
                ));
            }
            self.registered.push(key);
        }
        Ok(())
    }
}

pub(crate) async fn set_compact_mode<F>(
    app: AppHandle,
    compact: bool,
    apply: F,
) -> Result<(), String>
where
    F: FnOnce() -> Result<(), String> + Send + 'static,
{
    on_shortcuts(app, move |app, shortcuts| {
        let mut state = shortcuts.state.lock().map_err(|_| "无法切换阅读模式。")?;
        if compact {
            if state.compact {
                return apply();
            }
            state.register(app)?;
            if let Err(error) = apply() {
                state.unregister(app);
                return Err(error);
            }
            state.compact = true;
        } else {
            apply()?;
            state.unregister(app);
        }
        Ok(())
    })
    .await
}

pub(crate) fn release_shortcuts(app: AppHandle) {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(shortcuts) = app.try_state::<ReaderShortcuts>() {
            if let Ok(mut state) = shortcuts.state.lock() {
                state.unregister(&app);
            };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Action, Binding, ShortcutSettings};

    #[test]
    fn validates_duration_key_format_and_unique_bindings() {
        let mut settings = ShortcutSettings::defaults();
        assert_eq!(settings.temporary_hide_seconds, 10);
        settings.temporary_hide_seconds = 0;
        assert!(settings.validate().is_err());
        settings.temporary_hide_seconds = 10;
        let next = settings.shortcuts[&Action::Next].clone();
        settings.shortcuts.insert(Action::Previous, next);
        assert!(settings.validate().is_err());
        settings.shortcuts.insert(
            Action::Previous,
            Binding {
                modifier: None,
                key: "F12".into(),
            },
        );
        assert!(settings.validate().is_ok());
        settings.shortcuts.get_mut(&Action::Previous).unwrap().key = "KeyK".into();
        assert!(settings.validate().is_ok());
        settings.shortcuts.get_mut(&Action::Previous).unwrap().key = "AltLeft".into();
        assert!(settings.validate().is_err());
    }
}
