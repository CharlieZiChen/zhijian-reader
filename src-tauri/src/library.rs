use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::reader::{parse_book, ChapterContent};

const MAX_TXT_BYTES: u64 = 48 * 1024 * 1024;
const MAX_EPUB_BYTES: u64 = 128 * 1024 * 1024;
const STAGING_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    chapter_index: usize,
    paragraph_index: usize,
    offset_ratio: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text_offset: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    id: String,
    label: String,
    position: Position,
    created_at: u64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReaderState {
    position: Option<Position>,
    bookmarks: Vec<Bookmark>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_read_at: Option<u64>,
}

#[derive(Deserialize, Serialize)]
struct ChapterRecord {
    title: String,
    block_count: usize,
}

#[derive(Serialize)]
struct ChapterSummary {
    title: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct BookRecord {
    title: String,
    author: String,
    format: String,
    added_at: u64,
    chapters: Vec<ChapterRecord>,
    cover_data_url: Option<String>,
}

impl BookRecord {
    fn summarize(self, id: String, state: ReaderState) -> BookSummary {
        BookSummary {
            id,
            title: self.title,
            author: self.author,
            format: self.format,
            added_at: self.added_at,
            chapter_count: self.chapters.len(),
            chapters: self
                .chapters
                .into_iter()
                .map(|chapter| ChapterSummary {
                    title: chapter.title,
                })
                .collect(),
            cover_data_url: self.cover_data_url,
            last_read_at: state.last_read_at,
            position: state.position,
        }
    }

    fn validate_position(&self, position: &Position) -> Result<(), String> {
        let chapter = self
            .chapters
            .get(position.chapter_index)
            .ok_or("阅读位置的章节不存在。")?;
        if position.paragraph_index > chapter.block_count.saturating_sub(1)
            || !(0.0..=1.0).contains(&position.offset_ratio)
        {
            return Err("阅读位置超出了正文范围。".into());
        }
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookSummary {
    id: String,
    title: String,
    author: String,
    format: String,
    added_at: u64,
    chapter_count: usize,
    chapters: Vec<ChapterSummary>,
    cover_data_url: Option<String>,
    last_read_at: Option<u64>,
    position: Option<Position>,
}

#[derive(Serialize)]
struct ImportFailure {
    name: String,
    message: String,
}

#[derive(Default, Serialize)]
pub struct ImportReport {
    books: Vec<BookSummary>,
    errors: Vec<ImportFailure>,
}

struct StagedDirectory(PathBuf);

impl Drop for StagedDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone)]
pub struct Library {
    root: Arc<PathBuf>,
    changes: Arc<Mutex<()>>,
}

impl Library {
    pub fn open(root: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(root.join("books"))?;
        let staging = root.join(".staging");
        fs::create_dir_all(&staging)?;
        for entry in fs::read_dir(&staging)?.flatten() {
            let modified = entry.metadata().and_then(|metadata| metadata.modified());
            if modified
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > STAGING_LIFETIME)
            {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(Self {
            root: Arc::new(root),
            changes: Arc::new(Mutex::new(())),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, ()>, String> {
        self.changes
            .lock()
            .map_err(|_| "书库暂时不可用，请重新启动应用。".into())
    }

    fn book_path(&self, id: &str) -> Result<PathBuf, String> {
        if !is_book_id(id) {
            return Err("书籍编号无效。".into());
        }
        Ok(self.root.join("books").join(id))
    }

    fn stage(&self) -> Result<StagedDirectory, String> {
        let path = self.root.join(".staging").join(unique_token());
        fs::create_dir(&path).map_err(|error| io_message("无法创建导入目录", error))?;
        Ok(StagedDirectory(path))
    }

    pub fn list_books(&self) -> Result<Vec<BookSummary>, String> {
        let _guard = self.lock()?;
        let entries = fs::read_dir(self.root.join("books"))
            .map_err(|error| io_message("无法读取本地书架", error))?;
        let mut books = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| io_message("无法读取书架条目", error))?;
            let Some(id) = entry
                .file_name()
                .into_string()
                .ok()
                .filter(|id| is_book_id(id))
            else {
                continue;
            };
            let directory = entry.path();
            let book = match read_record(&directory) {
                Ok(book) => book,
                Err(error) => {
                    eprintln!("忽略无法读取的书库条目 {id}：{error}");
                    continue;
                }
            };
            let state = read_state(&directory).unwrap_or_default();
            books.push(book.summarize(id, state));
        }
        books.sort_by(|a, b| {
            b.last_read_at
                .unwrap_or(b.added_at)
                .cmp(&a.last_read_at.unwrap_or(a.added_at))
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(books)
    }

    pub fn import_books(&self, paths: Vec<String>) -> ImportReport {
        let mut report = ImportReport::default();
        for raw_path in paths {
            let path = Path::new(&raw_path);
            match self.import_one(path) {
                Ok(book) => {
                    if !report.books.iter().any(|previous| previous.id == book.id) {
                        report.books.push(book);
                    }
                }
                Err(message) => report.errors.push(ImportFailure {
                    name: path.file_name().map_or_else(
                        || "未知文件".into(),
                        |name| name.to_string_lossy().into_owned(),
                    ),
                    message,
                }),
            }
        }
        report
    }

    fn import_one(&self, path: &Path) -> Result<BookSummary, String> {
        let name = path.file_name().ok_or("请选择本地书籍文件。")?;
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let limit = match extension.as_str() {
            "txt" => MAX_TXT_BYTES,
            "epub" => MAX_EPUB_BYTES,
            _ => return Err("仅支持 TXT 和 EPUB 文件。".into()),
        };

        let stage = self.stage()?;
        let source_directory = stage.0.join("original");
        fs::create_dir(&source_directory).map_err(|error| io_message("无法准备原书目录", error))?;
        let stored_source = source_directory.join(name);
        let id = copy_and_digest(path, &stored_source, limit)?;
        let destination = self.book_path(&id)?;
        if destination.exists() {
            let _guard = self.lock()?;
            if destination.exists() {
                let record = read_record(&destination)?;
                return Ok(record.summarize(id, read_state(&destination)?));
            }
        }

        let parsed = parse_book(&stored_source, &extension)?;
        if parsed.chapters.is_empty() {
            return Err("未找到可阅读的章节。".into());
        }
        let mut chapters = Vec::with_capacity(parsed.chapters.len());
        for (chapter_index, chapter) in parsed.chapters.iter().enumerate() {
            write_json(&chapter_path(&stage.0, chapter_index), chapter)?;
            chapters.push(ChapterRecord {
                title: chapter.title.clone(),
                block_count: chapter.blocks.len(),
            });
        }
        let book = BookRecord {
            title: parsed.title,
            author: parsed.author,
            format: extension,
            added_at: now(),
            chapters,
            cover_data_url: parsed.cover_data_url,
        };
        write_json(&stage.0.join("book.json"), &book)?;

        let _guard = self.lock()?;
        // A separate import may have committed these bytes while we parsed.
        if destination.exists() {
            let record = read_record(&destination)?;
            return Ok(record.summarize(id, read_state(&destination)?));
        }
        if let Err(error) = fs::rename(&stage.0, &destination) {
            if destination.exists() {
                let record = read_record(&destination)?;
                return Ok(record.summarize(id, read_state(&destination)?));
            }
            return Err(io_message("无法提交导入文件", error));
        }
        Ok(book.summarize(id, ReaderState::default()))
    }

    pub fn open_chapter(&self, id: &str, chapter_index: usize) -> Result<ChapterContent, String> {
        let _guard = self.lock()?;
        let directory = self.book_path(id)?;
        read_json(&chapter_path(&directory, chapter_index))
            .map_err(|error| io_message("无法打开该章节", error))
    }

    pub fn get_state(&self, id: &str) -> Result<ReaderState, String> {
        let _guard = self.lock()?;
        let directory = self.book_path(id)?;
        if !directory.is_dir() {
            return Err("书籍已从书架移除。".into());
        }
        read_state(&directory)
    }

    pub fn save_position(&self, id: &str, position: Position) -> Result<(), String> {
        let _guard = self.lock()?;
        let directory = self.book_path(id)?;
        read_record(&directory)?.validate_position(&position)?;
        let mut state = read_state(&directory)?;
        let timestamp = now();
        if state.position.as_ref() == Some(&position)
            && state
                .last_read_at
                .is_some_and(|previous| timestamp.saturating_sub(previous) < 30_000)
        {
            return Ok(());
        }
        state.position = Some(position);
        state.last_read_at = Some(timestamp);
        write_state(&directory, &state)
    }

    pub fn add_bookmark(
        &self,
        id: &str,
        position: Position,
        label: String,
    ) -> Result<Bookmark, String> {
        let _guard = self.lock()?;
        let directory = self.book_path(id)?;
        let book = read_record(&directory)?;
        book.validate_position(&position)?;
        let mut state = read_state(&directory)?;
        let label = label.trim().chars().take(160).collect::<String>();
        let bookmark = Bookmark {
            id: unique_token(),
            label: if label.is_empty() {
                book.chapters[position.chapter_index].title.clone()
            } else {
                label
            },
            position,
            created_at: now(),
        };
        state.bookmarks.push(bookmark.clone());
        write_state(&directory, &state)?;
        Ok(bookmark)
    }

    pub fn remove_bookmark(&self, id: &str, bookmark_id: &str) -> Result<(), String> {
        let _guard = self.lock()?;
        let directory = self.book_path(id)?;
        if !directory.is_dir() {
            return Err("书籍已从书架移除。".into());
        }
        let mut state = read_state(&directory)?;
        let previous_count = state.bookmarks.len();
        state
            .bookmarks
            .retain(|bookmark| bookmark.id != bookmark_id);
        if state.bookmarks.len() != previous_count {
            write_state(&directory, &state)?;
        }
        Ok(())
    }

    pub fn remove_book(&self, id: &str) -> Result<(), String> {
        let directory = self.book_path(id)?;
        let discarded = self.stage()?;
        {
            let _guard = self.lock()?;
            match fs::rename(&directory, discarded.0.join("removed-book")) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(io_message("无法移除书籍", error)),
            }
        }
        Ok(())
    }
}

fn is_book_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn unique_token() -> String {
    let sequence = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    format!("{}-{}-{sequence}", std::process::id(), now())
}

fn chapter_path(directory: &Path, chapter_index: usize) -> PathBuf {
    directory.join(format!("chapter-{chapter_index}.json"))
}

fn read_record(directory: &Path) -> Result<BookRecord, String> {
    read_json(&directory.join("book.json")).map_err(|error| io_message("无法读取书籍信息", error))
}

fn read_state(directory: &Path) -> Result<ReaderState, String> {
    match read_json(&directory.join("reading.json")) {
        Ok(state) => Ok(state),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ReaderState::default()),
        Err(error) => Err(io_message("无法读取书签或阅读进度", error)),
    }
}

fn write_state(directory: &Path, state: &ReaderState) -> Result<(), String> {
    let temporary = directory.join(format!(".reading-{}.tmp", unique_token()));
    let result = write_json(&temporary, state).and_then(|()| {
        fs::rename(&temporary, directory.join("reading.json"))
            .map_err(|error| io_message("无法保存阅读记录", error))
    });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn read_json<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    let reader = BufReader::new(File::open(path)?);
    serde_json::from_reader(reader).map_err(io::Error::other)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| io_message("无法创建书库记录", error))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer(&mut writer, value)
        .map_err(|error| format!("无法写入书库记录：{error}"))?;
    writer
        .flush()
        .map_err(|error| io_message("无法保存书库记录", error))
}

fn copy_and_digest(source: &Path, target: &Path, limit: u64) -> Result<String, String> {
    let metadata = fs::metadata(source).map_err(|error| io_message("无法读取原书文件", error))?;
    if !metadata.is_file() {
        return Err("请选择书籍文件。".into());
    }
    if metadata.len() > limit {
        return Err(format!("书籍超过 {} MiB 的导入上限。", limit / 1024 / 1024));
    }
    let mut source = File::open(source).map_err(|error| io_message("无法打开原书文件", error))?;
    let mut target = File::create(target).map_err(|error| io_message("无法添加原书副本", error))?;
    let mut digest = Sha256::new();
    let mut total = 0;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let size = source
            .read(&mut buffer)
            .map_err(|error| io_message("无法读取原书内容", error))?;
        if size == 0 {
            break;
        }
        total += size as u64;
        if total > limit {
            return Err(format!("书籍超过 {} MiB 的导入上限。", limit / 1024 / 1024));
        }
        let bytes = &buffer[..size];
        target
            .write_all(bytes)
            .map_err(|error| io_message("无法写入原书副本", error))?;
        digest.update(bytes);
    }
    if total == 0 {
        return Err("文件为空。".into());
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn io_message(context: &str, error: io::Error) -> String {
    if error.kind() == io::ErrorKind::NotFound {
        format!("{context}，文件不存在。")
    } else {
        format!("{context}：{error}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books_and_reading_state_survive_restart_and_source_deletion() {
        let root = std::env::temp_dir().join(format!("zhijian-library-{}", unique_token()));
        fs::create_dir(&root).unwrap();
        let cleanup = StagedDirectory(root);
        let source = cleanup.0.join("测试书.txt");
        fs::write(
            &source,
            "第一章 风\n窗外传来风声。\n\n远处一盏灯仍然亮着。\n",
        )
        .unwrap();
        let path = source.to_str().unwrap().to_owned();
        let data = cleanup.0.join("library");
        let library = Library::open(data.clone()).unwrap();
        let mut imported = library.import_books(vec![path.clone(), path]);
        assert!(
            imported.errors.is_empty(),
            "{:?}",
            imported
                .errors
                .iter()
                .map(|error| &error.message)
                .collect::<Vec<_>>()
        );
        assert_eq!(imported.books.len(), 1);
        let book = imported.books.remove(0);
        assert_eq!(book.title, "测试书");
        assert_eq!(library.list_books().unwrap().len(), 1);

        let position = Position {
            chapter_index: 0,
            paragraph_index: 0,
            offset_ratio: 0.25,
            text_offset: Some(3),
        };
        let previous_position: Position =
            serde_json::from_str(r#"{"chapterIndex":0,"paragraphIndex":0,"offsetRatio":0.25}"#)
                .unwrap();
        assert_eq!(previous_position.text_offset, None);
        library.save_position(&book.id, position.clone()).unwrap();
        let mark = library
            .add_bookmark(&book.id, position.clone(), "风声".into())
            .unwrap();
        drop(library);
        fs::remove_file(&source).unwrap();

        let library = Library::open(data).unwrap();
        let state = library.get_state(&book.id).unwrap();
        assert_eq!(state.position, Some(position));
        assert_eq!(state.bookmarks[0].label, "风声");
        assert!(!library.open_chapter(&book.id, 0).unwrap().blocks.is_empty());
        library.remove_bookmark(&book.id, &mark.id).unwrap();
        assert!(library.get_state(&book.id).unwrap().bookmarks.is_empty());
        library.remove_book(&book.id).unwrap();
        assert!(library.list_books().unwrap().is_empty());
        assert!(library.get_state("../outside").is_err());
    }
}
