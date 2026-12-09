mod compact_appearance;
mod library;
mod reader;
mod reader_shortcuts;
mod window_modes;

use library::{BookSummary, Bookmark, ImportReport, Library, Position, ReaderState};
use reader::ChapterContent;
use reader_shortcuts::{QuitMenu, ReaderShortcuts};
use tauri::menu::{Menu, MenuItem, MenuItemKind};
use tauri::{Manager, State};

const QUIT_MENU_ID: &str = "zhijian-quit";

async fn on_disk<T, F>(library: State<'_, Library>, operation: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(Library) -> Result<T, String> + Send + 'static,
{
    let library = library.inner().clone();
    tauri::async_runtime::spawn_blocking(move || operation(library))
        .await
        .map_err(|error| format!("书库操作失败：{error}"))?
}

#[tauri::command]
async fn list_books(library: State<'_, Library>) -> Result<Vec<BookSummary>, String> {
    on_disk(library, |library| library.list_books()).await
}

#[tauri::command]
async fn import_books(
    library: State<'_, Library>,
    paths: Vec<String>,
) -> Result<ImportReport, String> {
    on_disk(library, move |library| Ok(library.import_books(paths))).await
}

#[tauri::command]
async fn open_chapter(
    library: State<'_, Library>,
    book_id: String,
    chapter_index: usize,
) -> Result<ChapterContent, String> {
    on_disk(library, move |library| {
        library.open_chapter(&book_id, chapter_index)
    })
    .await
}

#[tauri::command]
async fn get_state(library: State<'_, Library>, book_id: String) -> Result<ReaderState, String> {
    on_disk(library, move |library| library.get_state(&book_id)).await
}

#[tauri::command]
async fn save_position(
    library: State<'_, Library>,
    book_id: String,
    position: Position,
) -> Result<(), String> {
    on_disk(library, move |library| {
        library.save_position(&book_id, position)
    })
    .await
}

#[tauri::command]
async fn add_bookmark(
    library: State<'_, Library>,
    book_id: String,
    position: Position,
    label: String,
) -> Result<Bookmark, String> {
    on_disk(library, move |library| {
        library.add_bookmark(&book_id, position, label)
    })
    .await
}

#[tauri::command]
async fn remove_bookmark(
    library: State<'_, Library>,
    book_id: String,
    bookmark_id: String,
) -> Result<(), String> {
    on_disk(library, move |library| {
        library.remove_bookmark(&book_id, &bookmark_id)
    })
    .await
}

#[tauri::command]
async fn remove_book(library: State<'_, Library>, book_id: String) -> Result<(), String> {
    on_disk(library, move |library| library.remove_book(&book_id)).await
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .menu(|app| {
            let menu = Menu::default(app)?;
            if let Some(MenuItemKind::Submenu(application)) = menu.items()?.into_iter().next() {
                // Replace the stock macOS Quit item so closing runs the reader's save hook.
                if let Some(quit) = application.items()?.last() {
                    application.remove(quit)?;
                }
                let item =
                    MenuItem::with_id(app, QUIT_MENU_ID, "退出纸间书架", true, None::<&str>)?;
                application.append(&item)?;
                app.manage(QuitMenu(item));
            }
            Ok(menu)
        })
        .on_menu_event(|app, event| {
            if event.id() == QUIT_MENU_ID
                && !app
                    .get_webview_window("main")
                    .is_some_and(|window| window.close().is_ok())
            {
                app.exit(0);
            }
        })
        .setup(|app| {
            let directory = app.path().app_data_dir()?.join("library");
            app.manage(Library::open(directory)?);
            let shortcuts =
                ReaderShortcuts::open(app.path().app_config_dir()?.join("shortcuts.json"));
            shortcuts.install_quit_binding(app.handle())?;
            app.manage(shortcuts);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                reader_shortcuts::release_shortcuts(window.app_handle().clone());
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_books,
            import_books,
            open_chapter,
            get_state,
            save_position,
            add_bookmark,
            remove_bookmark,
            remove_book,
            compact_appearance::show_compact_appearance_menu,
            reader_shortcuts::get_shortcut_settings,
            reader_shortcuts::set_shortcut_settings,
            reader_shortcuts::set_shortcut_editor_active,
            reader_shortcuts::set_reader_shortcut_context,
            reader_shortcuts::run_reader_hide_action,
            window_modes::set_reader_window_mode,
            window_modes::focus_reader_window,
            window_modes::is_reader_window_visible,
            window_modes::resize_compact_window,
            window_modes::sample_reader_backdrop,
            window_modes::reader_capture_status,
            window_modes::request_reader_capture_permission,
            window_modes::open_reader_capture_settings,
        ])
        .build(tauri::generate_context!())
        .expect("无法打开纸间书架")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if matches!(event, tauri::RunEvent::Reopen { .. }) {
                if let Some(window) = app.get_webview_window("main") {
                    window_modes::reopen_reader_window(window);
                }
            }
        });
}
