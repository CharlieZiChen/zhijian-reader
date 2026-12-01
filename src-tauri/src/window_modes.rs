use serde::{Deserialize, Serialize};
use tauri::{Manager, WebviewWindow};

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
#[repr(i32)]
pub enum ReaderWindowMode {
    Normal = 0,
    Immersive = 1,
    Compact = 2,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReaderCaptureStatus {
    Granted,
    Required,
    Unsupported,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderBackdrop {
    background: String,
    foreground: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_size: Option<f64>,
}

#[tauri::command]
pub async fn set_reader_window_mode(
    window: WebviewWindow,
    mode: ReaderWindowMode,
) -> Result<(), String> {
    let app = window.app_handle().clone();
    crate::reader_shortcuts::set_compact_mode(app, mode == ReaderWindowMode::Compact, move || {
        platform::set_mode(window, mode)
    })
    .await
}

pub(crate) fn run_hide_action(window: WebviewWindow, permanent: bool, seconds: u32) {
    platform::run_hide_action(window, permanent, seconds);
}

pub(crate) fn needs_option_hotkey_fallback() -> bool {
    platform::needs_option_hotkey_fallback()
}

#[cfg(target_os = "macos")]
pub(crate) fn reopen_reader_window(window: WebviewWindow) {
    platform::reopen(window);
}

#[tauri::command]
pub async fn focus_reader_window(window: WebviewWindow) -> Result<(), String> {
    platform::focus(window).await
}

#[tauri::command]
pub async fn is_reader_window_visible(window: WebviewWindow) -> Result<bool, String> {
    platform::is_visible(window).await
}

#[tauri::command]
pub async fn resize_compact_window(window: WebviewWindow, delta: f64) -> Result<(), String> {
    if !delta.is_finite() {
        return Err("悬浮条宽度无效".into());
    }
    platform::resize(window, delta).await
}

#[tauri::command]
pub async fn sample_reader_backdrop(
    window: WebviewWindow,
) -> Result<Option<ReaderBackdrop>, String> {
    platform::sample(window).await
}

#[tauri::command]
pub fn reader_capture_status() -> ReaderCaptureStatus {
    platform::capture_status()
}

#[tauri::command]
pub async fn request_reader_capture_permission(window: WebviewWindow) -> Result<bool, String> {
    platform::request_permission(window).await
}

#[tauri::command]
pub async fn open_reader_capture_settings(window: WebviewWindow) -> Result<(), String> {
    platform::open_capture_settings(window).await
}

fn luminance(rgb: i32) -> f64 {
    let channel = |shift: i32| {
        let value = f64::from((rgb >> shift) & 0xff) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

fn backdrop(rgb: i32, nearby_foreground: i32, point_size: f64) -> Option<ReaderBackdrop> {
    let valid_color = 0..=0xff_ffff;
    if !valid_color.contains(&rgb) {
        return None;
    }
    let background = luminance(rgb) + 0.05;
    let use_nearby = valid_color.contains(&nearby_foreground) && {
        let foreground = luminance(nearby_foreground) + 0.05;
        foreground.max(background) / foreground.min(background) >= 4.5
    };
    let foreground = if use_nearby {
        nearby_foreground
    } else if background / 0.05 >= 1.05 / background {
        0
    } else {
        0xff_ffff
    };
    Some(ReaderBackdrop {
        background: format!("#{rgb:06x}"),
        foreground: format!("#{foreground:06x}"),
        font_size: (11.0..=23.0).contains(&point_size).then_some(point_size),
    })
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{backdrop, ReaderBackdrop, ReaderCaptureStatus, ReaderWindowMode};
    use std::{
        ffi::c_void,
        sync::mpsc::{sync_channel, SyncSender},
    };
    use tauri::WebviewWindow;

    extern "C" {
        fn zj_set_reader_window_mode(window: *mut c_void, mode: i32) -> i32;
        fn zj_resize_compact_window(window: *mut c_void, delta: f64) -> i32;
        fn zj_handle_reader_hide_shortcut(window: *mut c_void, permanent: i32, seconds: u32);
        fn zj_reopen_reader_window(window: *mut c_void);
        fn zj_focus_reader_window(window: *mut c_void);
        fn zj_is_reader_window_visible(window: *mut c_void) -> i32;
        fn zj_needs_option_hotkey_fallback() -> i32;
        fn zj_reader_capture_status() -> i32;
        fn zj_request_reader_capture_permission() -> i32;
        fn zj_open_reader_capture_settings() -> i32;
        fn zj_sample_reader_backdrop(
            window: *mut c_void,
            completion: extern "C" fn(*mut c_void, i32, i32, f64),
            context: *mut c_void,
        );
    }

    fn window_result(result: i32) -> Result<(), String> {
        match result {
            0 => Ok(()),
            1 => Err("请先退出 macOS 全屏，再切换阅读模式。".into()),
            2 => Err("当前窗口未进入摸鱼模式。".into()),
            3 => Err("当前显示器没有足够的窗口空间。".into()),
            _ => Err("无法调整阅读窗口。".into()),
        }
    }

    fn on_main_blocking<T, F>(window: WebviewWindow, operation: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(WebviewWindow) -> Result<T, String> + Send + 'static,
    {
        let (send, receive) = sync_channel(1);
        let context = window.clone();
        window
            .run_on_main_thread(move || {
                let _ = send.send(operation(context));
            })
            .map_err(|error| format!("无法访问阅读窗口：{error}"))?;
        receive
            .recv()
            .map_err(|error| format!("无法访问阅读窗口：{error}"))?
    }

    async fn on_main<T, F>(window: WebviewWindow, operation: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(WebviewWindow) -> Result<T, String> + Send + 'static,
    {
        tauri::async_runtime::spawn_blocking(move || on_main_blocking(window, operation))
            .await
            .map_err(|error| format!("阅读窗口操作失败：{error}"))?
    }

    fn native_window(window: &WebviewWindow) -> Result<*mut c_void, String> {
        window
            .ns_window()
            .map_err(|error| format!("无法访问阅读窗口：{error}"))
    }

    pub fn set_mode(window: WebviewWindow, mode: ReaderWindowMode) -> Result<(), String> {
        on_main_blocking(window, move |window| {
            let native = native_window(&window)?;
            // AppKit changes must run on the main thread with a live NSWindow.
            window_result(unsafe { zj_set_reader_window_mode(native, mode as i32) })
        })
    }

    pub fn run_hide_action(window: WebviewWindow, permanent: bool, seconds: u32) {
        let context = window.clone();
        let _ = window.run_on_main_thread(move || {
            if let Ok(native) = native_window(&context) {
                unsafe { zj_handle_reader_hide_shortcut(native, i32::from(permanent), seconds) };
            }
        });
    }

    pub fn needs_option_hotkey_fallback() -> bool {
        unsafe { zj_needs_option_hotkey_fallback() != 0 }
    }

    pub fn reopen(window: WebviewWindow) {
        let context = window.clone();
        let _ = window.run_on_main_thread(move || {
            if let Ok(native) = native_window(&context) {
                unsafe { zj_reopen_reader_window(native) };
            }
        });
    }

    pub async fn focus(window: WebviewWindow) -> Result<(), String> {
        on_main(window, move |window| {
            let native = native_window(&window)?;
            unsafe { zj_focus_reader_window(native) };
            Ok(())
        })
        .await
    }

    pub async fn is_visible(window: WebviewWindow) -> Result<bool, String> {
        on_main(window, move |window| {
            let native = native_window(&window)?;
            Ok(unsafe { zj_is_reader_window_visible(native) != 0 })
        })
        .await
    }

    pub async fn resize(window: WebviewWindow, delta: f64) -> Result<(), String> {
        on_main(window, move |window| {
            let native = native_window(&window)?;
            window_result(unsafe { zj_resize_compact_window(native, delta) })
        })
        .await
    }

    pub fn capture_status() -> ReaderCaptureStatus {
        // The permission check does not access a window or prompt.
        match unsafe { zj_reader_capture_status() } {
            0 => ReaderCaptureStatus::Granted,
            1 => ReaderCaptureStatus::Required,
            _ => ReaderCaptureStatus::Unsupported,
        }
    }

    pub async fn request_permission(window: WebviewWindow) -> Result<bool, String> {
        on_main(window, |_| {
            Ok(unsafe { zj_request_reader_capture_permission() != 0 })
        })
        .await
    }

    pub async fn open_capture_settings(window: WebviewWindow) -> Result<(), String> {
        on_main(window, |_| {
            if unsafe { zj_open_reader_capture_settings() } != 0 {
                Ok(())
            } else {
                Err("无法打开系统设置。请在「隐私与安全性」中找到屏幕录制权限。".into())
            }
        })
        .await
    }

    extern "C" fn finish_sample(context: *mut c_void, rgb: i32, text_rgb: i32, point_size: f64) {
        // The native adapter completes each request once, including its timeout path.
        let send = unsafe { Box::from_raw(context.cast::<SyncSender<Option<ReaderBackdrop>>>()) };
        let _ = send.send(backdrop(rgb, text_rgb, point_size));
    }

    pub async fn sample(window: WebviewWindow) -> Result<Option<ReaderBackdrop>, String> {
        let (send, receive) = sync_channel(1);
        let context = window.clone();
        window
            .run_on_main_thread(move || {
                let Ok(native) = native_window(&context) else {
                    let _ = send.send(None);
                    return;
                };
                let sender = Box::into_raw(Box::new(send)).cast();
                unsafe { zj_sample_reader_backdrop(native, finish_sample, sender) };
            })
            .map_err(|error| format!("无法访问阅读窗口：{error}"))?;
        let sample = tauri::async_runtime::spawn_blocking(move || receive.recv())
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        Ok(sample)
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{ReaderBackdrop, ReaderCaptureStatus, ReaderWindowMode};
    use tauri::WebviewWindow;

    pub fn set_mode(_: WebviewWindow, _: ReaderWindowMode) -> Result<(), String> {
        Err("该阅读窗口模式需要 macOS。".into())
    }

    pub fn run_hide_action(_: WebviewWindow, _: bool, _: u32) {}

    pub fn needs_option_hotkey_fallback() -> bool {
        false
    }

    pub async fn focus(_: WebviewWindow) -> Result<(), String> {
        Err("该阅读窗口模式需要 macOS。".into())
    }

    pub async fn is_visible(_: WebviewWindow) -> Result<bool, String> {
        Ok(false)
    }

    pub async fn resize(_: WebviewWindow, _: f64) -> Result<(), String> {
        Err("该阅读窗口模式需要 macOS。".into())
    }

    pub async fn sample(_: WebviewWindow) -> Result<Option<ReaderBackdrop>, String> {
        Ok(None)
    }

    pub fn capture_status() -> ReaderCaptureStatus {
        ReaderCaptureStatus::Unsupported
    }

    pub async fn request_permission(_: WebviewWindow) -> Result<bool, String> {
        Ok(false)
    }

    pub async fn open_capture_settings(_: WebviewWindow) -> Result<(), String> {
        Err("该功能需要 macOS。".into())
    }
}

#[cfg(test)]
mod tests {
    use super::backdrop;

    #[test]
    fn contrast_follows_the_captured_color() {
        assert!(backdrop(-1, -1, 0.0).is_none());
        assert!(backdrop(0x100_0000, -1, 0.0).is_none());
        let light = backdrop(0xeae5dc, -1, 0.0).unwrap();
        assert_eq!(light.background, "#eae5dc");
        assert_eq!(light.foreground, "#000000");
        assert_eq!(backdrop(0x10223a, -1, 0.0).unwrap().foreground, "#ffffff");
        assert_eq!(backdrop(0x747474, -1, 0.0).unwrap().foreground, "#ffffff");
        assert_eq!(backdrop(0x787878, -1, 0.0).unwrap().foreground, "#000000");
        let matched = backdrop(0xf0f0f0, 0x204060, 17.0).unwrap();
        assert_eq!(matched.foreground, "#204060");
        assert_eq!(matched.font_size, Some(17.0));
        let low_contrast = backdrop(0xf0f0f0, 0xf5f5f5, f64::NAN).unwrap();
        assert_eq!(low_contrast.foreground, "#000000");
        assert_eq!(low_contrast.font_size, None);
    }
}
