use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{menu::MenuItem, AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::window_modes::{needs_option_hotkey_fallback, run_hide_action};

const DEFAULT_SETTINGS: &str = include_str!("../../src/defaultShortcuts.json");
const SHORTCUT_EVENT: &str = "reader-shortcut";
const STATUS_EVENT: &str = "reader-shortcut-status";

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
    OpenCompactTypography,
    CycleCompactAppearance,
    ExitMode,
    TemporaryHide,
    TogglePermanentHide,
    Quit,
}

const ACTIONS: [Action; 16] = [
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
    Action::OpenCompactTypography,
    Action::CycleCompactAppearance,
    Action::ExitMode,
    Action::TemporaryHide,
    Action::TogglePermanentHide,
    Action::Quit,
];

const COMPACT_APPEARANCE_ACTIONS: [Action; 2] = [
    Action::OpenCompactTypography,
    Action::CycleCompactAppearance,
];

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::ImportBooks => "导入书籍",
            Self::SearchLibrary => "搜索书架",
            Self::OpenSettings => "打开设置",
            Self::AddBookmark => "添加书签",
            Self::ToggleImmersive => "切换沉浸阅读",
            Self::ToggleCompact => "切换摸鱼模式",
            Self::Previous => "上一章或上一行",
            Self::Next => "下一章或下一行",
            Self::ResizeNarrower => "缩窄悬浮条",
            Self::ResizeWider => "加宽悬浮条",
            Self::OpenCompactTypography => "调整悬浮条字体",
            Self::CycleCompactAppearance => "切换悬浮条锁定状态",
            Self::ExitMode => "退出阅读模式或返回书架",
            Self::TemporaryHide => "临时隐藏",
            Self::TogglePermanentHide => "永久隐藏或恢复",
            Self::Quit => "退出纸间书架",
        }
    }

    fn works_in(self, has_book: bool, compact: bool) -> bool {
        match self {
            Self::Previous | Self::Next | Self::AddBookmark | Self::ToggleCompact => has_book,
            Self::ToggleImmersive => has_book && !compact,
            Self::TemporaryHide
            | Self::TogglePermanentHide
            | Self::ResizeNarrower
            | Self::ResizeWider => compact,
            Self::OpenCompactTypography | Self::CycleCompactAppearance => has_book && compact,
            Self::ImportBooks => !compact,
            Self::SearchLibrary => !has_book,
            Self::OpenSettings | Self::ExitMode | Self::Quit => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum ShortcutScope {
    Window,
    Global,
    Compact,
}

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

    fn native_key(&self, action: Action) -> Result<Shortcut, String> {
        let accelerator = self.accelerator();
        accelerator.parse().map_err(|_| {
            format!(
                "系统不支持将「{}」的 {accelerator} 注册为全局快捷键。",
                action.label()
            )
        })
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
    #[serde(default)]
    scopes: BTreeMap<Action, ShortcutScope>,
    temporary_hide_seconds: u32,
}

impl ShortcutSettings {
    fn defaults() -> Self {
        let settings: Self =
            serde_json::from_str(DEFAULT_SETTINGS).expect("默认快捷键设置格式无效");
        settings.validate().expect("默认快捷键设置无效");
        settings
    }

    fn migrate_legacy_settings(&mut self) {
        if self.shortcuts.len() == ACTIONS.len() && self.scopes.len() == ACTIONS.len() {
            return;
        }
        let defaults = Self::defaults();
        for action in COMPACT_APPEARANCE_ACTIONS {
            if self.shortcuts.contains_key(&action) {
                continue;
            }
            let preferred = &defaults.shortcuts[&action];
            let binding = if self.shortcuts.values().any(|binding| binding == preferred) {
                // Keep both preferred keys available for their respective actions.
                ["Semicolon", "Quote", "BracketLeft", "BracketRight", "Slash"]
                    .into_iter()
                    .map(str::to_owned)
                    .chain(('A'..='Z').map(|letter| format!("Key{letter}")))
                    .map(|key| Binding {
                        modifier: Some(Modifier::Control),
                        key,
                    })
                    .find(|candidate| !self.shortcuts.values().any(|binding| binding == candidate))
                    .expect("新增排版快捷键应有空闲的 Control 组合键")
            } else {
                preferred.clone()
            };
            self.shortcuts.insert(action, binding);
            self.scopes
                .entry(action)
                .or_insert(defaults.scopes[&action]);
        }
        for (action, default_scope) in defaults.scopes {
            let previously_global =
                matches!(action, Action::TemporaryHide | Action::TogglePermanentHide);
            let unchanged = self.shortcuts.get(&action) == defaults.shortcuts.get(&action);
            let scope = if unchanged || previously_global {
                default_scope
            } else {
                ShortcutScope::Window
            };
            self.scopes.entry(action).or_insert(scope);
        }
    }

    fn validate(&self) -> Result<(), String> {
        if !(1..=3600).contains(&self.temporary_hide_seconds) {
            return Err("临时隐藏时长须为 1–3600 秒的整数。".into());
        }
        let mut used = HashSet::new();
        for action in ACTIONS {
            let binding = self.shortcuts.get(&action).ok_or("快捷键设置不完整。")?;
            if !self.scopes.contains_key(&action) {
                return Err("快捷键作用范围不完整。".into());
            }
            binding.validate()?;
            if !used.insert(binding) {
                return Err("同一个快捷键只能分配给一个操作。".into());
            }
        }
        Ok(())
    }

    fn compatibility_binding(&self, action: Action, restricted_option: bool) -> Option<Binding> {
        if !restricted_option || self.scopes[&action] == ShortcutScope::Window {
            return None;
        }
        let alternate = match action {
            Action::TemporaryHide => "Digit1",
            Action::TogglePermanentHide => "Digit2",
            Action::ToggleImmersive => "Digit4",
            Action::Previous => "Digit7",
            Action::Next => "Digit8",
            Action::ToggleCompact => "Digit9",
            Action::ExitMode => "Digit0",
            _ => return None,
        };
        let binding = &self.shortcuts[&action];
        (binding.modifier == Some(Modifier::Alt)).then(|| Binding {
            modifier: Some(Modifier::Control),
            key: alternate.into(),
        })
    }

    fn effective_binding(
        &self,
        action: Action,
        restricted_option: bool,
    ) -> Result<Cow<'_, Binding>, String> {
        let chosen = &self.shortcuts[&action];
        if !restricted_option || chosen.modifier != Some(Modifier::Alt) {
            return Ok(Cow::Borrowed(chosen));
        }
        let alternate = self.compatibility_binding(action, restricted_option).ok_or_else(|| {
            format!(
                "这台 Mac 的纯 ⌥ 组合键无法稳定用于全局操作。请为「{}」选择 ⌃ 或 ⌘ 组合键，或改为仅窗口内。",
                action.label()
            )
        })?;
        if let Some((owner, _)) = self
            .shortcuts
            .iter()
            .find(|(&owner, binding)| owner != action && **binding == alternate)
        {
            return Err(format!(
                "「{}」的后台备用键 {} 与「{}」冲突。请更改其中一项。",
                action.label(),
                alternate.accelerator(),
                owner.label()
            ));
        }
        Ok(Cow::Owned(alternate))
    }
}

pub(crate) struct QuitMenu(pub(crate) MenuItem<tauri::Wry>);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutStatus {
    registered: Vec<Action>,
    conflicts: Vec<ShortcutConflict>,
    compatibility_bindings: BTreeMap<Action, Binding>,
}

#[derive(Clone, Serialize)]
struct ShortcutConflict {
    action: Action,
    message: String,
}

impl ShortcutStatus {
    fn publish(&self, app: &AppHandle) {
        let _ = app.emit_to("main", STATUS_EVENT, self);
    }
}

struct RegisteredShortcut {
    key: Shortcut,
    enabled: Arc<AtomicBool>,
}

struct ShortcutStateData {
    settings: ShortcutSettings,
    compact: bool,
    frontend_ready: bool,
    has_book: bool,
    editor_active: bool,
    restricted_option: bool,
    registered: BTreeMap<Action, RegisteredShortcut>,
    preview_keys: Vec<(Action, Shortcut)>,
    last_conflicts: BTreeMap<Action, String>,
    hide_seconds: Arc<AtomicU32>,
    saving: Arc<AtomicBool>,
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
            .map(|mut settings| {
                settings.migrate_legacy_settings();
                settings
            })
            .filter(|settings| settings.validate().is_ok())
            .unwrap_or_else(ShortcutSettings::defaults);
        let hide_seconds = settings.temporary_hide_seconds;
        Self {
            path,
            state: Mutex::new(ShortcutStateData {
                settings,
                compact: false,
                frontend_ready: false,
                has_book: false,
                editor_active: false,
                restricted_option: needs_option_hotkey_fallback(),
                registered: BTreeMap::new(),
                preview_keys: Vec::new(),
                last_conflicts: BTreeMap::new(),
                hide_seconds: Arc::new(AtomicU32::new(hide_seconds)),
                saving: Arc::new(AtomicBool::new(false)),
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
    mut settings: ShortcutSettings,
) -> Result<ShortcutSettings, String> {
    settings.migrate_legacy_settings();
    settings.validate()?;
    on_shortcuts(app, move |app, shortcuts| {
        let mut state = shortcuts.state.lock().map_err(|_| "无法保存快捷键设置。")?;
        state.saving.store(true, Ordering::Relaxed);
        let result = state.apply_settings(app, &shortcuts.path, settings);
        state.saving.store(false, Ordering::Relaxed);
        result
    })
    .await
}

#[tauri::command]
pub async fn set_reader_shortcut_context(
    app: AppHandle,
    has_book: bool,
) -> Result<ShortcutStatus, String> {
    on_shortcuts(app, move |app, shortcuts| {
        let mut state = shortcuts.state.lock().map_err(|_| "无法更新快捷键状态。")?;
        state.frontend_ready = true;
        state.has_book = has_book;
        let status = state.reconcile(app);
        status.publish(app);
        Ok(status)
    })
    .await
}

#[tauri::command]
pub async fn set_shortcut_editor_active(app: AppHandle, active: bool) -> Result<(), String> {
    on_shortcuts(app, move |app, shortcuts| {
        let mut state = shortcuts.state.lock().map_err(|_| "无法打开快捷键设置。")?;
        state.editor_active = active;
        state.reconcile(app).publish(app);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn run_reader_hide_action(window: WebviewWindow, permanent: bool) -> Result<(), String> {
    let app = window.app_handle().clone();
    on_shortcuts(app, move |_, shortcuts| {
        let state = shortcuts.state.lock().map_err(|_| "无法读取悬浮条状态。")?;
        if state.compact && !state.editor_active {
            run_hide_action(window, permanent, state.settings.temporary_hide_seconds);
        }
        Ok(())
    })
    .await
}

impl ShortcutStateData {
    fn wants_native(&self, action: Action) -> bool {
        self.frontend_ready
            && !self.editor_active
            && action.works_in(self.has_book, self.compact)
            && match self.settings.scopes[&action] {
                ShortcutScope::Window => false,
                ShortcutScope::Global => true,
                ShortcutScope::Compact => self.compact,
            }
    }

    fn apply_settings(
        &mut self,
        app: &AppHandle,
        path: &Path,
        settings: ShortcutSettings,
    ) -> Result<ShortcutSettings, String> {
        if let Err(error) = self.preview_changes(app, &settings) {
            self.reconcile(app).publish(app);
            return Err(error);
        }
        let previous = std::mem::replace(&mut self.settings, settings);
        let status = self.reconcile(app);
        let conflict = (!self.editor_active)
            .then(|| {
                status
                    .conflicts
                    .iter()
                    .find(|conflict| binding_changed(&previous, &self.settings, conflict.action))
            })
            .flatten();
        let saved = match conflict {
            Some(conflict) => Err(conflict.message.clone()),
            None => write_settings(path, &self.settings)
                .map_err(|error| format!("无法保存快捷键设置：{error}")),
        };
        if let Err(error) = saved {
            self.settings = previous;
            self.reconcile(app).publish(app);
            return Err(error);
        }
        self.hide_seconds
            .store(self.settings.temporary_hide_seconds, Ordering::Relaxed);
        status.publish(app);
        Ok(self.settings.clone())
    }

    fn preview_changes(
        &mut self,
        app: &AppHandle,
        settings: &ShortcutSettings,
    ) -> Result<(), String> {
        for action in ACTIONS {
            if settings.scopes[&action] == ShortcutScope::Window {
                continue;
            }
            let changed = binding_changed(&self.settings, settings, action);
            let binding = match settings.effective_binding(action, self.restricted_option) {
                Ok(binding) if changed => binding,
                Ok(_) => continue,
                Err(error)
                    if changed
                        || self
                            .settings
                            .effective_binding(action, self.restricted_option)
                            .is_ok() =>
                {
                    return Err(error)
                }
                Err(_) => continue,
            };
            let key = binding.native_key(action)?;
            if self.registered.values().any(|entry| entry.key == key) {
                continue;
            }
            app.global_shortcut()
                .register(key)
                .map_err(|error| registration_error(action, &binding, &error))?;
            if let Err(error) = app.global_shortcut().unregister(key) {
                self.preview_keys.push((action, key));
                return Err(format!(
                    "无法释放「{}」的测试快捷键：{error}",
                    action.label()
                ));
            }
        }
        Ok(())
    }

    fn reconcile(&mut self, app: &AppHandle) -> ShortcutStatus {
        let mut desired = BTreeMap::new();
        let mut conflicts = if self.editor_active {
            self.last_conflicts.clone()
        } else {
            BTreeMap::new()
        };
        for action in ACTIONS {
            if self.wants_native(action) {
                match self
                    .settings
                    .effective_binding(action, self.restricted_option)
                    .and_then(|binding| {
                        binding
                            .native_key(action)
                            .map(|key| (key, binding.into_owned()))
                    }) {
                    Ok(registration) => {
                        desired.insert(action, registration);
                    }
                    Err(error) => {
                        conflicts.insert(action, error);
                    }
                }
            }
        }
        if self.editor_active || desired.contains_key(&Action::Quit) {
            if let Err(error) = set_quit_binding(app, None) {
                desired.remove(&Action::Quit);
                conflicts.insert(Action::Quit, error);
            }
        }
        self.preview_keys.retain(|(action, key)| {
            if let Err(error) = app.global_shortcut().unregister(*key) {
                conflicts.insert(
                    *action,
                    format!("无法释放「{}」的测试快捷键：{error}", action.label()),
                );
                true
            } else {
                false
            }
        });
        self.registered.retain(|action, entry| {
            if desired
                .get(action)
                .is_some_and(|(key, _)| key == &entry.key)
            {
                entry.enabled.store(true, Ordering::Relaxed);
                return true;
            }
            entry.enabled.store(false, Ordering::Relaxed);
            if let Err(error) = app.global_shortcut().unregister(entry.key) {
                conflicts.insert(
                    *action,
                    format!("无法释放「{}」的全局快捷键：{error}", action.label()),
                );
                true
            } else {
                false
            }
        });
        for (action, (key, binding)) in desired {
            if !self.registered.contains_key(&action) {
                match self.register_action(app, action, key, &binding) {
                    Ok(entry) => {
                        self.registered.insert(action, entry);
                    }
                    Err(error) => {
                        conflicts.insert(action, error);
                    }
                }
            }
        }
        let registered: Vec<_> = self
            .registered
            .iter()
            .filter(|(_, entry)| entry.enabled.load(Ordering::Relaxed))
            .map(|(&action, _)| action)
            .collect();
        if !self.editor_active && !registered.contains(&Action::Quit) {
            if let Err(error) = set_quit_binding(app, Some(&self.settings)) {
                conflicts.insert(Action::Quit, error);
            }
        }
        if !self.editor_active {
            self.last_conflicts.clone_from(&conflicts);
        }
        ShortcutStatus {
            registered,
            conflicts: conflicts
                .into_iter()
                .map(|(action, message)| ShortcutConflict { action, message })
                .collect(),
            compatibility_bindings: ACTIONS
                .into_iter()
                .filter_map(|action| {
                    self.settings
                        .compatibility_binding(action, self.restricted_option)
                        .map(|binding| (action, binding))
                })
                .collect(),
        }
    }

    fn register_action(
        &self,
        app: &AppHandle,
        action: Action,
        key: Shortcut,
        binding: &Binding,
    ) -> Result<RegisteredShortcut, String> {
        let enabled = Arc::new(AtomicBool::new(true));
        let delivery = enabled.clone();
        let saving = self.saving.clone();
        let hide_seconds = self.hide_seconds.clone();
        let pressed = AtomicBool::new(false);
        app.global_shortcut()
            .on_shortcut(key, move |app, _, event| match event.state {
                ShortcutState::Pressed
                    if delivery.load(Ordering::Relaxed)
                        && !saving.load(Ordering::Relaxed)
                        && !pressed.swap(true, Ordering::Relaxed) =>
                {
                    dispatch_action(app, action, hide_seconds.load(Ordering::Relaxed));
                }
                ShortcutState::Released => pressed.store(false, Ordering::Relaxed),
                _ => {}
            })
            .map_err(|error| registration_error(action, binding, &error))?;
        Ok(RegisteredShortcut { key, enabled })
    }
}

fn binding_changed(
    previous: &ShortcutSettings,
    candidate: &ShortcutSettings,
    action: Action,
) -> bool {
    previous.shortcuts[&action] != candidate.shortcuts[&action]
        || previous.scopes[&action] != candidate.scopes[&action]
}

fn registration_error(action: Action, binding: &Binding, error: &impl std::fmt::Display) -> String {
    format!(
        "无法注册「{}」的全局快捷键 {}。请换一个未被 macOS 或其他应用占用的按键。({error})",
        action.label(),
        binding.accelerator(),
    )
}

fn dispatch_action(app: &AppHandle, action: Action, hide_seconds: u32) {
    if matches!(action, Action::TemporaryHide | Action::TogglePermanentHide) {
        if let Some(window) = app.get_webview_window("main") {
            run_hide_action(window, action == Action::TogglePermanentHide, hide_seconds);
        }
    } else {
        let _ = app.emit_to("main", SHORTCUT_EVENT, action);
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
        apply()?;
        state.compact = compact;
        state.reconcile(app).publish(app);
        Ok(())
    })
    .await
}

pub(crate) fn release_shortcuts(app: AppHandle) {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(shortcuts) = app.try_state::<ReaderShortcuts>() {
            if let Ok(mut state) = shortcuts.state.lock() {
                state.frontend_ready = false;
                state.compact = false;
                state.has_book = false;
                state.editor_active = false;
                let _ = state.reconcile(&app);
            };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        Action, Binding, Modifier, ReaderShortcuts, ShortcutScope, ShortcutSettings, ACTIONS,
        COMPACT_APPEARANCE_ACTIONS,
    };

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

    #[test]
    fn migrates_legacy_bindings_without_turning_custom_local_keys_global() {
        let mut legacy = serde_json::to_value(ShortcutSettings::defaults()).unwrap();
        legacy.as_object_mut().unwrap().remove("scopes");
        legacy["shortcuts"]["previous"] = serde_json::json!({ "modifier": null, "key": "KeyG" });
        legacy["shortcuts"]["temporaryHide"]["key"] = serde_json::json!("Digit7");

        let mut migrated: ShortcutSettings = serde_json::from_value(legacy).unwrap();
        migrated.migrate_legacy_settings();
        assert!(migrated.validate().is_ok());
        assert_eq!(migrated.scopes[&Action::Previous], ShortcutScope::Window);
        assert_eq!(migrated.shortcuts[&Action::Previous].key, "KeyG");
        assert_eq!(migrated.scopes[&Action::Next], ShortcutScope::Global);
        assert_eq!(
            migrated.scopes[&Action::TemporaryHide],
            ShortcutScope::Compact
        );
        assert_eq!(migrated.shortcuts[&Action::TemporaryHide].key, "Digit7");
    }

    #[test]
    fn adds_appearance_keys_without_overwriting_existing_bindings_and_scopes() {
        let mut older = ShortcutSettings::defaults();
        for action in COMPACT_APPEARANCE_ACTIONS {
            older.shortcuts.remove(&action);
            older.scopes.remove(&action);
        }
        older.temporary_hide_seconds = 18;
        older.shortcuts.insert(
            Action::Previous,
            Binding {
                modifier: Some(Modifier::Control),
                key: "Comma".into(),
            },
        );
        older.scopes.insert(Action::Previous, ShortcutScope::Window);
        older.scopes.insert(Action::Next, ShortcutScope::Compact);

        let mut migrated = older.clone();
        migrated.migrate_legacy_settings();
        assert!(migrated.validate().is_ok());
        for (action, binding) in &older.shortcuts {
            assert_eq!(&migrated.shortcuts[action], binding);
            assert_eq!(migrated.scopes[action], older.scopes[action]);
        }
        assert_eq!(migrated.temporary_hide_seconds, 18);
        assert_eq!(
            migrated.shortcuts[&Action::OpenCompactTypography].accelerator(),
            "Ctrl+Semicolon"
        );
        assert_eq!(
            migrated.shortcuts[&Action::CycleCompactAppearance].accelerator(),
            "Ctrl+Period"
        );
        for action in COMPACT_APPEARANCE_ACTIONS {
            assert_eq!(migrated.scopes[&action], ShortcutScope::Compact);
        }

        older.shortcuts.insert(
            Action::Next,
            Binding {
                modifier: Some(Modifier::Control),
                key: "Period".into(),
            },
        );
        older.migrate_legacy_settings();
        assert!(older.validate().is_ok());
        assert_eq!(
            older.shortcuts[&Action::CycleCompactAppearance].accelerator(),
            "Ctrl+Quote"
        );
    }

    #[test]
    fn default_registration_tracks_context_and_editor_state() {
        let shortcuts = ReaderShortcuts::open(std::path::PathBuf::new());
        let mut state = shortcuts.state.lock().unwrap();
        assert!(ACTIONS
            .into_iter()
            .all(|action| !state.wants_native(action)));
        for action in ACTIONS {
            if state.settings.scopes[&action] != ShortcutScope::Window {
                assert!(state.settings.shortcuts[&action].native_key(action).is_ok());
            }
        }
        state.frontend_ready = true;
        assert!(state.wants_native(Action::ExitMode));
        assert!(!state.wants_native(Action::Previous));
        state.has_book = true;
        assert!(state.wants_native(Action::Previous));
        assert!(state.wants_native(Action::ToggleCompact));
        assert!(!state.wants_native(Action::TemporaryHide));
        assert!(COMPACT_APPEARANCE_ACTIONS
            .into_iter()
            .all(|action| !state.wants_native(action)));
        assert!(!state.wants_native(Action::Quit));
        state.compact = true;
        assert!(state.wants_native(Action::TemporaryHide));
        assert!(state.wants_native(Action::ResizeWider));
        assert!(COMPACT_APPEARANCE_ACTIONS
            .into_iter()
            .all(|action| state.wants_native(action)));
        assert!(!state.wants_native(Action::ToggleImmersive));
        state.editor_active = true;
        assert!(ACTIONS
            .into_iter()
            .all(|action| !state.wants_native(action)));
    }

    #[test]
    fn early_sequoia_handles_option_global_bindings_without_changing_window_keys() {
        let mut settings = ShortcutSettings::defaults();
        assert_eq!(
            settings
                .effective_binding(Action::Next, true)
                .unwrap()
                .accelerator(),
            "Ctrl+Digit8"
        );
        assert_eq!(
            settings
                .effective_binding(Action::Next, false)
                .unwrap()
                .accelerator(),
            "Alt+ArrowRight"
        );
        settings
            .shortcuts
            .get_mut(&Action::AddBookmark)
            .unwrap()
            .modifier = Some(Modifier::Control);
        settings
            .shortcuts
            .get_mut(&Action::AddBookmark)
            .unwrap()
            .key = "Digit8".into();
        assert!(settings.effective_binding(Action::Next, true).is_err());
        settings
            .shortcuts
            .get_mut(&Action::ToggleCompact)
            .unwrap()
            .key = "Backquote".into();
        assert_eq!(
            settings
                .effective_binding(Action::ToggleCompact, true)
                .unwrap()
                .accelerator(),
            "Ctrl+Digit9"
        );
        settings
            .shortcuts
            .get_mut(&Action::AddBookmark)
            .unwrap()
            .modifier = Some(Modifier::Alt);
        assert!(settings
            .effective_binding(Action::AddBookmark, true)
            .is_err());
        settings.scopes.insert(Action::Next, ShortcutScope::Window);
        assert!(settings.compatibility_binding(Action::Next, true).is_none());
    }
}
