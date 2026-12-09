use serde::{Deserialize, Serialize};
use tauri::WebviewWindow;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[repr(i32)]
pub enum CompactAppearanceMode {
    Auto = 0,
    Typography = 1,
    Appearance = 2,
}

#[derive(Serialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
pub enum CompactAppearanceAction {
    Mode(CompactAppearanceMode),
    Size(i32),
    Font(String),
}

#[tauri::command]
pub async fn show_compact_appearance_menu(
    window: WebviewWindow,
    mode: CompactAppearanceMode,
    font: String,
    size: u32,
    typography_only: bool,
) -> Result<Option<CompactAppearanceAction>, String> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;

        let font = CString::new(font).map_err(|_| "悬浮条字体名称无效。".to_owned())?;
        let size = size.clamp(11, 23) as i32;
        let (send, mut receive) = tauri::async_runtime::channel(1);
        let context = window.clone();
        window
            .run_on_main_thread(move || {
                let result = context
                    .ns_window()
                    .map(|native| platform::show_menu(native, mode, &font, size, typography_only))
                    .map_err(|error| format!("无法访问悬浮条窗口：{error}"));
                let _ = send.try_send(result);
            })
            .map_err(|error| format!("无法打开悬浮条菜单：{error}"))?;
        receive
            .recv()
            .await
            .ok_or_else(|| "无法获取悬浮条菜单选择。".to_owned())?
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, mode, font, size, typography_only);
        Err("悬浮条菜单需要 macOS。".to_owned())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{CompactAppearanceAction, CompactAppearanceMode};
    use std::ffi::{c_char, c_void, CStr};

    extern "C" {
        fn zj_show_compact_appearance_menu(
            window: *mut c_void,
            mode: i32,
            font: *const c_char,
            size: i32,
            typography_only: i32,
            completion: extern "C" fn(*mut c_void, i32, i32, *const c_char),
            context: *mut c_void,
        );
    }

    pub(super) fn show_menu(
        window: *mut c_void,
        mode: CompactAppearanceMode,
        font: &CStr,
        size: i32,
        typography_only: bool,
    ) -> Option<CompactAppearanceAction> {
        let mut selection = None;
        // AppKit tracks the menu synchronously, with both pointers valid until it closes.
        unsafe {
            zj_show_compact_appearance_menu(
                window,
                mode as i32,
                font.as_ptr(),
                size,
                typography_only as i32,
                set_selection,
                (&mut selection as *mut Option<CompactAppearanceAction>).cast(),
            );
        }
        selection
    }

    extern "C" fn set_selection(
        context: *mut c_void,
        action: i32,
        value: i32,
        font: *const c_char,
    ) {
        let selection = match (action, value) {
            (1, 0) => CompactAppearanceAction::Mode(CompactAppearanceMode::Auto),
            (1, 1) => CompactAppearanceAction::Mode(CompactAppearanceMode::Typography),
            (1, 2) => CompactAppearanceAction::Mode(CompactAppearanceMode::Appearance),
            (2, -1 | 1) => CompactAppearanceAction::Size(value),
            (3, _) if !font.is_null() => {
                // AppKit owns the UTF-8 bytes only for the duration of the callback.
                let Ok(font) = unsafe { CStr::from_ptr(font) }.to_str() else {
                    return;
                };
                CompactAppearanceAction::Font(font.to_owned())
            }
            _ => return,
        };
        // show_menu borrows this slot on the same thread for one synchronous invocation.
        unsafe { *context.cast::<Option<CompactAppearanceAction>>() = Some(selection) };
    }
}
