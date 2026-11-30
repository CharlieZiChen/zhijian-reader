export interface Position {
  chapterIndex: number
  paragraphIndex: number
  offsetRatio: number
  textOffset?: number
}

export interface BookSummary {
  id: string
  title: string
  author?: string | null
  format: 'txt' | 'epub'
  addedAt: number
  chapterCount: number
  chapters: Array<{ title: string }>
  coverDataUrl?: string | null
  lastReadAt?: number | null
  position?: Position | null
}

export interface Bookmark {
  id: string
  label: string
  position: Position
  createdAt: number
}

export interface ReaderState {
  position?: Position | null
  bookmarks: Bookmark[]
}

export interface ReaderBlock {
  type: 'paragraph' | 'heading' | 'quote' | 'image'
  text?: string | null
  html?: string | null
  src?: string | null
  alt?: string | null
  level?: number | null
}

export interface ChapterContent {
  title: string
  blocks: ReaderBlock[]
}

export interface ImportReport {
  books: BookSummary[]
  errors: Array<{ name: string; message: string }>
}
