<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { open } from '@tauri-apps/plugin-dialog'
import Icon from './Icon.vue'
import BookCover from './BookCover.vue'
import ShortcutSettingsDialog from './ShortcutSettings.vue'
import {
  compactTypographyKey, manualCompactSize, nextCompactAppearanceMode, readCompactTypography, updateCompactAppearance,
  type CompactAppearance, type CompactAppearanceAction, type CompactPalette,
} from './compactAppearance'
import { compactLinePosition, findCompactLine, layoutCompactLines, type CompactLine } from './compactLines'
import {
  defaultShortcutSettings, shortcutActionForEvent, shortcutAriaLabel, shortcutLabel,
  type ShortcutAction, type ShortcutBinding, type ShortcutConflict, type ShortcutSettingsData,
} from './shortcuts'
import type { Bookmark, BookSummary, ChapterContent, ImportReport, Position, ReaderState } from './types'

type Theme = 'paper' | 'white' | 'night'
type ReadingMode = 'normal' | 'immersive' | 'compact'
type CaptureStatus = 'granted' | 'required' | 'unsupported' | 'unknown'
type Backdrop = { background: string; foreground: string; fontSize?: number | null }
type ReaderTextRun = { node: Text; offset: number }
type ReaderSettings = { size: number; lineHeight: number; theme: Theme; face: 'serif' | 'sans' }
type NativeShortcutStatus = {
  registered: ShortcutAction[]
  conflicts: ShortcutConflict[]
  compatibilityBindings: Partial<Record<ShortcutAction, ShortcutBinding>>
}
type ShortcutInterface = 'importBooks' | 'searchLibrary' | 'openSettings'
const defaultSettings: ReaderSettings = { size: 21, lineHeight: 1.9, theme: 'paper', face: 'serif' }
const captureSetupNotice = '当前应用尚未获得录屏权限'

function startupSettings(): ReaderSettings {
  try {
    const saved = JSON.parse(localStorage.getItem('paper-shelf-reader') ?? '{}') as Partial<ReaderSettings>
    return {
      size: Number.isFinite(saved.size) ? Math.max(15, Math.min(32, saved.size!)) : defaultSettings.size,
      lineHeight: Number.isFinite(saved.lineHeight) ? Math.max(1.5, Math.min(2.5, saved.lineHeight!)) : defaultSettings.lineHeight,
      theme: saved.theme === 'white' || saved.theme === 'night' ? saved.theme : 'paper',
      face: saved.face === 'sans' ? 'sans' : 'serif',
    }
  } catch {
    return { ...defaultSettings }
  }
}

const books = ref<BookSummary[]>([])
const loadingLibrary = ref(true)
const libraryError = ref('')
const importing = ref(false)
const query = ref('')
const searchBox = ref<HTMLInputElement | null>(null)
const listMode = ref(localStorage.getItem('paper-shelf-layout') === 'list')
const bookMenu = ref('')
const confirmBook = shallowRef<BookSummary | null>(null)
const deleting = ref(false)
const currentBook = shallowRef<BookSummary | null>(null)
const readingState = ref<ReaderState>({ bookmarks: [] })
const chapterIndex = ref(0)
const chapter = shallowRef<ChapterContent | null>(null)
const chapterLoading = ref(false)
const chapterError = ref('')
const settings = ref(startupSettings())
const settingsOpen = ref(false)
const shortcutSettings = shallowRef(defaultShortcutSettings())
const shortcutSettingsOpen = ref(false)
const shortcutSettingsSaving = ref(false)
const shortcutSettingsError = ref('')
const shortcutConflicts = shallowRef<ShortcutConflict[]>([])
const registeredShortcuts = shallowRef(new Set<ShortcutAction>())
const compatibilityBindings = shallowRef<NativeShortcutStatus['compatibilityBindings']>({})
const sidebarOpen = ref(true)
const readerTab = ref<'contents' | 'bookmarks'>('contents')
const readerScroll = ref<HTMLElement | null>(null)
const notice = ref<{ text: string; details: string[]; error?: boolean } | null>(null)
const bookmarkBusy = ref(false)
const chapterPercent = ref(0)
const readingMode = ref<ReadingMode>('normal')
const changingMode = ref(false)
const captureStatus = ref<CaptureStatus>('unknown')
const capturePromptOpen = ref(false)
const requestingCapturePermission = ref(false)
const compactPanel = ref<HTMLElement | null>(null)
const compactViewport = ref<HTMLElement | null>(null)
const compactLines = shallowRef<CompactLine[]>([])
const compactLineIndex = ref(0)
const backdrop = shallowRef<Backdrop | null>(null)
const compactAppearance = shallowRef<CompactAppearance>({
  mode: 'auto',
  manual: readCompactTypography(localStorage.getItem(compactTypographyKey)),
  palette: null,
})

let noticeTimer: number | undefined
let saveTimer: number | undefined
let openRequest = 0
let resizeFrame = 0
let backdropTimer: number | undefined
let backdropSession = 0
let backdropSampling = false
let backdropRequest: Promise<Backdrop | null> | undefined
let compactMenuOpen = false
let captureStatusRequest: Promise<CaptureStatus> | undefined
let capturePromptShown = false
let capturePermissionRequested = false
let compactResizeObserver: ResizeObserver | undefined
let compactLayoutChapter: ChapterContent | null = null
let compactLayoutWidth = 0
let compactLayoutFont = ''
let lastCompactWheel = -Infinity
let compactResizeDelta = 0
let resizingCompact = false
let closeUnlisten: (() => void) | undefined
let nativeShortcutUnlisteners: UnlistenFn[] = []
let shortcutContextQueue = Promise.resolve()
let globalShortcutQueue = Promise.resolve()
let nativeShortcutsReady = false
let shortcutContextHasBook: boolean | undefined
let shortcutSettingsLoad: Promise<void> | undefined
let shortcutSettingsReturnFocus: HTMLElement | null = null
let destroyed = false
let ignoreScrollUntil = 0
let initialRestore: { position: Position; expires: number } | null = null
let latestPosition: Position | null = null
const saveQueue = new Map<string, Promise<void>>()
const persistedPositions = new Map<string, Position>()

const recentBook = computed(() => books.value.reduce<BookSummary | null>((latest, book) =>
  book.lastReadAt && (!latest?.lastReadAt || book.lastReadAt > latest.lastReadAt) ? book : latest, null))
const visibleBooks = computed(() => {
  const text = query.value.trim().toLocaleLowerCase()
  const items = text ? books.value.filter(book =>
    [book.title, book.author ?? '', book.format].some(value => value.toLocaleLowerCase().includes(text))) : books.value
  return [...items].sort((a, b) => b.addedAt - a.addedAt || a.title.localeCompare(b.title, 'zh-CN'))
})
const readerStyle = computed(() => ({
  '--reader-size': `${settings.value.size}px`,
  '--reader-leading': String(settings.value.lineHeight),
  '--reader-family': settings.value.face === 'serif' ? 'var(--serif)' : 'var(--sans)',
}))
const compactText = computed(() => compactLines.value[compactLineIndex.value]?.text ?? '')
const automaticCompactSize = computed(() => {
  const sampled = backdrop.value?.fontSize
  // Keep one line within the compact window's fixed height.
  return typeof sampled === 'number' && Number.isFinite(sampled) && sampled > 0
    ? Math.max(10, Math.min(24, Math.round(sampled))) : 15
})
const automaticCompactTypography = computed(() => ({
  font: settings.value.face === 'serif' ? 'Songti SC' : '__reader-sans',
  size: automaticCompactSize.value,
}))
const manualCompactTypography = computed(() =>
  compactAppearance.value.mode === 'auto' ? null : compactAppearance.value.manual)
const compactFontSize = computed(() => manualCompactTypography.value?.size ?? automaticCompactSize.value)
const compactFontFamily = computed(() => {
  const font = manualCompactTypography.value?.font
  if (font === '__reader-sans') return 'var(--sans)'
  if (font === 'Songti SC') return 'var(--serif)'
  return font ? `${JSON.stringify(font)}, var(--reader-family)` : undefined
})
const compactStyle = computed(() => ({
  ...readerStyle.value,
  '--compact-bg': compactAppearance.value.palette?.background ?? backdrop.value?.background,
  '--compact-fg': compactAppearance.value.palette?.foreground ?? backdrop.value?.foreground,
  '--compact-font-size': `${compactFontSize.value}px`,
  '--compact-font-family': compactFontFamily.value,
}))
const currentBookPercent = computed(() => {
  const count = currentBook.value?.chapterCount ?? 0
  return count ? Math.max(0, Math.min(100, Math.round((chapterIndex.value + chapterPercent.value / 100) / count * 100))) : 0
})

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function keyLabel(action: ShortcutAction, background = false): string {
  const alternate = background ? compatibilityBindings.value[action] : undefined
  return shortcutLabel(alternate ?? shortcutSettings.value.shortcuts[action])
}

function ariaKeyLabel(action: ShortcutAction): string {
  return shortcutAriaLabel(shortcutSettings.value.shortcuts[action])
}

function shortcutTitle(title: string, action: ShortcutAction): string {
  return `${title}（${keyLabel(action)}）`
}

const compactHelp = computed(() => [
  compactAppearance.value.mode === 'appearance' ? '已锁定排版和配色'
    : compactAppearance.value.mode === 'typography' ? '仅锁定排版' : '自动排版',
  compactAppearance.value.mode === 'appearance' ? '配色已固定'
    : backdrop.value ? '已匹配背景' : captureStatus.value === 'granted' ? '正在获取背景' : '正在使用阅读主题',
  '右键设置排版',
  `${keyLabel('openCompactTypography', true)} 调整字体和字号`,
  `${keyLabel('cycleCompactAppearance', true)} 切换锁定状态`,
  `${keyLabel('previous', true)} / ${keyLabel('next', true)} 或滚轮逐行切换`,
  `${keyLabel('resizeNarrower')} / ${keyLabel('resizeWider')} 调整宽度`,
  `${keyLabel('temporaryHide', true)} 隐藏 ${shortcutSettings.value.temporaryHideSeconds} 秒`,
  `${keyLabel('togglePermanentHide', true)} 切换隐藏`,
  `${keyLabel('exitMode', true)} 返回`,
].join(' · '))

async function loadShortcutSettings() {
  try {
    shortcutSettings.value = await invoke<ShortcutSettingsData>('get_shortcut_settings')
  } catch (error) {
    console.error('无法读取快捷键设置', error)
  }
}

async function openShortcutSettings() {
  if (shortcutSettingsOpen.value || changingMode.value) return
  if (readingMode.value === 'compact') {
    await changeReaderMode('normal')
    if (readingMode.value === 'compact') return
  }
  await shortcutSettingsLoad
  if (destroyed || shortcutSettingsOpen.value) return
  shortcutSettingsReturnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null
  settingsOpen.value = false
  shortcutSettingsError.value = ''
  shortcutSettingsOpen.value = true
}

async function closeShortcutSettings() {
  if (shortcutSettingsSaving.value) return
  shortcutSettingsOpen.value = false
  await nextTick()
  if (shortcutSettingsReturnFocus?.isConnected) shortcutSettingsReturnFocus.focus({ preventScroll: true })
  else readerScroll.value?.focus({ preventScroll: true })
  shortcutSettingsReturnFocus = null
}

async function saveShortcutSettings(candidate: ShortcutSettingsData) {
  if (shortcutSettingsSaving.value) return
  shortcutSettingsSaving.value = true
  shortcutSettingsError.value = ''
  try {
    shortcutSettings.value = await invoke<ShortcutSettingsData>('set_shortcut_settings', { settings: candidate })
  } catch (error) {
    shortcutSettingsError.value = errorText(error)
  } finally {
    shortcutSettingsSaving.value = false
  }
  if (!shortcutSettingsError.value) await closeShortcutSettings()
}

function syncNativeShortcutContext() {
  if (!nativeShortcutsReady) return
  shortcutContextQueue = shortcutContextQueue.then(async () => {
    const hasBook = currentBook.value !== null
    if (destroyed || hasBook === shortcutContextHasBook) return
    await invoke<NativeShortcutStatus>('set_reader_shortcut_context', { hasBook })
    shortcutContextHasBook = hasBook
  }).catch(error => console.error('无法更新全局快捷键的阅读状态', error))
}

async function startNativeShortcuts() {
  const unlisteners: UnlistenFn[] = []
  try {
    unlisteners.push(await listen<NativeShortcutStatus>('reader-shortcut-status', ({ payload }) => {
      if (destroyed) return
      registeredShortcuts.value = new Set(payload.registered)
      compatibilityBindings.value = payload.compatibilityBindings ?? {}
      if (!shortcutSettingsOpen.value || payload.conflicts.length) {
        shortcutConflicts.value = payload.conflicts
      }
    }, { target: 'main' }))
    unlisteners.push(await listen<ShortcutAction>('reader-shortcut', ({ payload }) => {
      globalShortcutQueue = globalShortcutQueue.then(() => dispatchNativeShortcut(payload))
        .catch(error => console.error('无法执行全局快捷键', error))
    }, { target: 'main' }))
    if (!destroyed) {
      nativeShortcutUnlisteners = unlisteners
      nativeShortcutsReady = true
      syncNativeShortcutContext()
      return
    }
  } catch (error) {
    console.error('无法监听全局快捷键', error)
  }
  unlisteners.forEach(unlisten => unlisten())
}

function notify(text: string, details: string[] = [], error = false) {
  window.clearTimeout(noticeTimer)
  notice.value = { text, details, error }
  if (details.length === 0 && !error) {
    noticeTimer = window.setTimeout(() => { notice.value = null }, 2600)
  }
}

function setListMode(enabled: boolean) {
  listMode.value = enabled
  localStorage.setItem('paper-shelf-layout', enabled ? 'list' : 'grid')
}

async function refreshLibrary() {
  try {
    books.value = await invoke<BookSummary[]>('list_books')
    libraryError.value = ''
  } catch (error) {
    libraryError.value = errorText(error)
  } finally {
    loadingLibrary.value = false
  }
}

async function importBooks() {
  if (importing.value) return
  importing.value = true
  try {
    const selected = await open({
      title: '导入本地书籍', multiple: true, directory: false,
      filters: [{ name: 'TXT 和 EPUB 书籍', extensions: ['txt', 'epub'] }],
    })
    const filePaths = typeof selected === 'string' ? [selected] : selected
    if (!filePaths?.length) return
    const result = await invoke<ImportReport>('import_books', { paths: filePaths })
    await refreshLibrary()
    if (result.errors.length) {
      notify(result.books.length ? `已导入 ${result.books.length} 本，部分文件未导入` : '导入未完成',
        result.errors.map(({ name, message }) => `${name} · ${message}`), true)
    } else {
      notify(result.books.length === 1 ? `「${result.books[0]?.title}」已加入书架` : `已导入 ${result.books.length} 本书`)
    }
  } catch (error) {
    notify('导入未完成', [errorText(error)], true)
  } finally {
    importing.value = false
  }
}

async function removeBook() {
  const book = confirmBook.value
  if (!book || deleting.value) return
  deleting.value = true
  try {
    await invoke('remove_book', { bookId: book.id })
    books.value = books.value.filter(item => item.id !== book.id)
    confirmBook.value = null
    notify('书籍已从书架移除')
  } catch (error) {
    notify('无法移除书籍', [errorText(error)], true)
  } finally {
    deleting.value = false
  }
}

function samePosition(a: Position | null | undefined, b: Position): boolean {
  return a != null && a.chapterIndex === b.chapterIndex &&
    a.paragraphIndex === b.paragraphIndex && a.textOffset === b.textOffset &&
    Math.abs(a.offsetRatio - b.offsetRatio) < 0.000001
}

function readerTextRuns(block: HTMLElement, source: string | null | undefined): ReaderTextRun[] {
  if (!source) return []
  const walker = document.createTreeWalker(block, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT)
  const pieces: string[] = []
  const runs: ReaderTextRun[] = []
  let offset = 0
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node instanceof Text && node.length) {
      pieces.push(node.data)
      if (!node.parentElement?.closest('rt, rp')) runs.push({ node, offset })
      offset += node.length
    } else if (node instanceof HTMLBRElement) {
      pieces.push('\n')
      offset++
    }
  }
  return pieces.join('') === source ? runs : []
}

function characterRect(range: Range, node: Text, offset: number): DOMRect | undefined {
  const start = offset > 0 && (node.data.charCodeAt(offset) & 0xfc00) === 0xdc00 ? offset - 1 : offset
  const size = (node.data.codePointAt(start) ?? 0) > 0xffff ? 2 : 1
  range.setStart(node, start)
  range.setEnd(node, Math.min(node.length, start + size))
  const rect = range.getBoundingClientRect()
  return rect.height > 0 ? rect : undefined
}

function textOffsetAtLine(block: HTMLElement, source: string | null | undefined, origin: number): number | undefined {
  const range = document.createRange()
  for (const { node, offset } of readerTextRuns(block, source)) {
    range.selectNodeContents(node)
    if (range.getBoundingClientRect().bottom <= origin) continue
    let first = 0
    let last = node.length
    while (first < last) {
      const middle = (first + last) >>> 1
      const rect = characterRect(range, node, middle)
      if (!rect || rect.bottom <= origin) first = middle + 1
      else last = middle
    }
    if (first < node.length) return offset + first
  }
}

function textOffsetTop(block: HTMLElement, source: string | null | undefined, offset: number): number | undefined {
  const runs = readerTextRuns(block, source)
  const run = runs.find(item => item.offset + item.node.length > offset) ?? runs.at(-1)
  if (run) {
    const index = Math.max(0, Math.min(run.node.length - 1, offset - run.offset))
    return characterRect(document.createRange(), run.node, index)?.top
  }
}

function measurePosition(measureText = false): Position | null {
  const area = readerScroll.value
  if (!area || !chapter.value || chapterLoading.value) return null
  const blocks = area.querySelectorAll<HTMLElement>('[data-reader-block]')
  const origin = area.getBoundingClientRect().top + 45
  let lo = 0
  let hi = blocks.length
  while (lo < hi) {
    const middle = (lo + hi) >>> 1
    if (blocks[middle]!.getBoundingClientRect().bottom <= origin) lo = middle + 1
    else hi = middle
  }
  const index = Math.min(lo, Math.max(0, blocks.length - 1))
  const block = blocks[index]
  const bounds = block?.getBoundingClientRect()
  const offsetRatio = bounds?.height ? Math.max(0, Math.min(1, (origin - bounds.top) / bounds.height)) : 0
  const textOffset = measureText && block ? textOffsetAtLine(block, chapter.value.blocks[index]?.text, origin) : undefined
  return { chapterIndex: chapterIndex.value, paragraphIndex: index, offsetRatio, textOffset }
}

function updateChapterPercent() {
  const area = readerScroll.value
  if (area) {
    const distance = area.scrollHeight - area.clientHeight
    chapterPercent.value = distance < 2 ? 100 : Math.max(0, Math.min(100, area.scrollTop / distance * 100))
  }
}

function scrollToPosition(position: Position) {
  const area = readerScroll.value
  if (!area) return
  const blocks = area.querySelectorAll<HTMLElement>('[data-reader-block]')
  const block = blocks[Math.min(position.paragraphIndex, blocks.length - 1)]
  const bounds = block?.getBoundingClientRect()
  const textTop = block && position.textOffset !== undefined
    ? textOffsetTop(block, chapter.value?.blocks[position.paragraphIndex]?.text, position.textOffset)
    : undefined
  ignoreScrollUntil = performance.now() + 150
  const top = position.paragraphIndex === 0 && position.offsetRatio === 0 && !position.textOffset ? 0 : bounds
    ? area.scrollTop + (textTop ?? bounds.top + bounds.height * position.offsetRatio) - area.getBoundingClientRect().top - 45
    : 0
  area.scrollTop = Math.max(0, top)
  latestPosition = position
  updateChapterPercent()
}

function savePosition(book: BookSummary, position: Position) {
  const id = book.id
  if (samePosition(persistedPositions.get(id), position)) return
  persistedPositions.set(id, position)
  const now = Date.now()
  const revised = { ...book, position, lastReadAt: now }
  books.value = books.value.map(item => item.id === id ? revised : item)
  if (currentBook.value?.id === id) {
    currentBook.value = revised
    readingState.value.position = position
  }
  const operation = (saveQueue.get(id) ?? Promise.resolve()).then(async () => {
    try {
      await invoke('save_position', { bookId: id, position })
    } catch (error) {
      if (samePosition(persistedPositions.get(id), position)) persistedPositions.delete(id)
      notify('阅读进度未保存', [errorText(error)], true)
    }
  }).finally(() => {
    if (saveQueue.get(id) === operation) saveQueue.delete(id)
  })
  saveQueue.set(id, operation)
}

function flushPosition() {
  window.clearTimeout(saveTimer)
  const book = currentBook.value
  if (book && latestPosition && latestPosition.chapterIndex === chapterIndex.value && chapter.value) {
    savePosition(book, latestPosition)
  }
}

function schedulePositionSave() {
  window.clearTimeout(saveTimer)
  saveTimer = window.setTimeout(flushPosition, 320)
}

function noteUserScrollIntent() {
  initialRestore = null
  ignoreScrollUntil = 0
}

function trackScroll() {
  updateChapterPercent()
  if (changingMode.value || readingMode.value === 'compact' || performance.now() < ignoreScrollUntil) return
  const measured = measurePosition()
  if (!measured) return
  latestPosition = measured
  schedulePositionSave()
}

function onImageLoaded() {
  if (initialRestore && performance.now() < initialRestore.expires) scrollToPosition(initialRestore.position)
  else updateChapterPercent()
}

function rebuildCompactLines(position = latestPosition, last = false) {
  const viewport = compactViewport.value
  const content = chapter.value
  if (!viewport || !content) return
  const width = Math.floor(viewport.getBoundingClientRect().width)
  if (width <= 0) return
  const { fontStyle, fontWeight, fontSize, fontFamily } = getComputedStyle(viewport)
  const font = `${fontStyle} ${fontWeight} ${fontSize} ${fontFamily}`
  if (compactLayoutChapter !== content || compactLayoutWidth !== width || compactLayoutFont !== font) {
    compactLines.value = layoutCompactLines(content.blocks, width, font)
    compactLayoutChapter = content
    compactLayoutWidth = width
    compactLayoutFont = font
  }
  compactLineIndex.value = last ? Math.max(0, compactLines.value.length - 1)
    : position ? findCompactLine(compactLines.value, position) : 0
}

function selectCompactLine(index: number) {
  const line = compactLines.value[index]
  if (!line) return
  compactLineIndex.value = index
  latestPosition = compactLinePosition(line, chapterIndex.value)
  schedulePositionSave()
}

function stepCompactLine(direction: -1 | 1, focusContent = true) {
  const book = currentBook.value
  if (!book || changingMode.value || chapterLoading.value) return
  const index = compactLineIndex.value + direction
  if (index >= 0 && compactLines.value[index] && !chapterError.value) {
    selectCompactLine(index)
    return
  }
  const nextChapter = chapterIndex.value + direction
  if (nextChapter >= 0 && nextChapter < book.chapterCount) {
    void loadChapter(nextChapter, undefined, direction < 0, focusContent)
  }
}

function onCompactWheel(event: WheelEvent) {
  event.preventDefault()
  const delta = Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX
  const now = performance.now()
  if (!delta || now - lastCompactWheel < 155) return
  lastCompactWheel = now
  stepCompactLine(delta < 0 ? -1 : 1)
}

function dragCompactWindow(event: MouseEvent) {
  if (event.button !== 0 || event.ctrlKey) return
  event.preventDefault()
  void getCurrentWindow().startDragging().catch(error => console.error(error))
}

function displayedCompactPalette(): CompactPalette | null {
  if (!compactPanel.value) return null
  const { backgroundColor, color } = getComputedStyle(compactPanel.value)
  return { background: backgroundColor, foreground: color }
}

async function openCompactAppearanceMenu(typographyOnly = false) {
  if (compactMenuOpen || !compactPanel.value || readingMode.value !== 'compact' || changingMode.value) return
  const displayed = displayedCompactPalette()
  compactMenuOpen = true
  stopBackdropSampling(false)
  try {
    const current = compactAppearance.value.manual ?? automaticCompactTypography.value
    const action = await invoke<CompactAppearanceAction | null>('show_compact_appearance_menu', {
      mode: compactAppearance.value.mode,
      font: current.font,
      size: manualCompactSize(current.size),
      typographyOnly,
    })
    if (action && !destroyed && readingMode.value === 'compact' && !changingMode.value) {
      applyCompactAppearance(action, displayed)
    }
  } catch (error) {
    console.error('无法打开悬浮条排版菜单', error)
  } finally {
    compactMenuOpen = false
    if (!destroyed) startBackdropSampling()
  }
}

function applyCompactAppearance(action: CompactAppearanceAction, displayed: CompactPalette | null) {
  const before = compactAppearance.value
  const next = updateCompactAppearance(before, action, automaticCompactTypography.value, displayed)
  if (next === before) return
  compactAppearance.value = next
  if (next.mode !== before.mode) {
    if (next.mode === 'appearance') stopBackdropSampling(false)
    else if (before.mode === 'appearance') startBackdropSampling()
  }
  if (next.manual && next.manual !== before.manual) {
    try {
      localStorage.setItem(compactTypographyKey, JSON.stringify(next.manual))
    } catch (error) {
      console.error('无法保存悬浮条排版', error)
    }
  }
}

function resetCompactAppearance() {
  compactAppearance.value = { mode: 'auto', manual: compactAppearance.value.manual, palette: null }
}

async function resizeCompactWindow(delta: number) {
  if (!delta || readingMode.value !== 'compact') return
  compactResizeDelta += delta
  if (resizingCompact) return
  resizingCompact = true
  try {
    while (compactResizeDelta && readingMode.value === 'compact') {
      const amount = compactResizeDelta
      compactResizeDelta = 0
      await invoke('resize_compact_window', { delta: amount })
    }
  } catch (error) {
    console.error('调整悬浮条宽度失败', error)
  } finally {
    compactResizeDelta = 0
    resizingCompact = false
  }
}

function startCompactResize(event: PointerEvent) {
  if (event.button !== 0 || !(event.currentTarget instanceof HTMLElement)) return
  const edge = event.currentTarget
  const pointer = event.pointerId
  let lastX = event.screenX
  edge.setPointerCapture(pointer)
  const sizeOnMove = (move: PointerEvent) => {
    if (move.pointerId !== pointer) return
    const delta = move.screenX - lastX
    lastX = move.screenX
    void resizeCompactWindow(delta)
  }
  const endResize = () => {
    edge.removeEventListener('pointermove', sizeOnMove)
  }
  edge.addEventListener('pointermove', sizeOnMove)
  edge.addEventListener('lostpointercapture', endResize, { once: true })
}

async function refreshCaptureStatus(fresh = false): Promise<CaptureStatus> {
  if (fresh && captureStatusRequest) await captureStatusRequest
  captureStatusRequest ??= invoke<CaptureStatus>('reader_capture_status').catch(() => 'unknown' as const)
    .then(status => {
      captureStatus.value = status
      if (status !== 'granted') {
        backdrop.value = null
      } else if (notice.value?.text === captureSetupNotice) {
        notice.value = null
      }
      return status
    }).finally(() => { captureStatusRequest = undefined })
  return captureStatusRequest
}

function stopBackdropSampling(resetColors = true) {
  ++backdropSession
  backdropSampling = false
  window.clearTimeout(backdropTimer)
  if (resetColors) backdrop.value = null
}

function startBackdropSampling() {
  if (backdropSampling || compactMenuOpen || readingMode.value !== 'compact' ||
      compactAppearance.value.mode === 'appearance') return
  backdropSampling = true
  const session = ++backdropSession
  let nextPreflight = 0
  const sample = async () => {
    if (performance.now() >= nextPreflight) {
      await refreshCaptureStatus()
      nextPreflight = performance.now() + 3600
    }
    if (session !== backdropSession) return
    if (captureStatus.value === 'granted') {
      try {
        // The native sample checks whether the compact window is actually visible.
        // A sample from before a rapid lock/unlock can still be finishing.
        if (backdropRequest) await backdropRequest.catch(() => null)
        if (session !== backdropSession) return
        backdropRequest = invoke<Backdrop | null>('sample_reader_backdrop')
          .finally(() => { backdropRequest = undefined })
        const appearance = await backdropRequest
        const previous = backdrop.value
        if (session === backdropSession && appearance && captureStatus.value === 'granted' &&
          (appearance.background !== previous?.background || appearance.foreground !== previous?.foreground ||
            appearance.fontSize !== previous?.fontSize)) {
          backdrop.value = appearance
        }
      } catch (error) {
        console.debug('本次悬浮条取色未完成', error)
      }
    }
    if (session === backdropSession) {
      backdropTimer = window.setTimeout(sample, captureStatus.value === 'granted' ? 850 : 1600)
    }
  }
  void sample()
}

async function changeReaderMode(mode: ReadingMode, focusContent = true) {
  if (mode === readingMode.value || changingMode.value || !currentBook.value) return
  if (mode !== 'normal' && !chapter.value) return
  const position = mode === 'compact' ? measurePosition(true) ?? latestPosition : latestPosition ?? measurePosition()
  changingMode.value = true
  settingsOpen.value = false
  initialRestore = null
  if (position) latestPosition = position
  flushPosition()
  try {
    await invoke('set_reader_window_mode', { mode })
    readingMode.value = mode
    await nextTick()
    if (mode === 'compact') {
      lastCompactWheel = -Infinity
      rebuildCompactLines(position)
      if (focusContent) compactViewport.value?.focus({ preventScroll: true })
      startBackdropSampling()
    } else {
      stopBackdropSampling()
      resetCompactAppearance()
      if (position && position.chapterIndex === chapterIndex.value) scrollToPosition(position)
      if (focusContent) readerScroll.value?.focus({ preventScroll: true })
    }
  } catch (error) {
    notify('无法切换阅读模式', [errorText(error)], true)
  } finally {
    changingMode.value = false
  }
}

async function openCompactReader(focusContent = true) {
  if (changingMode.value || capturePromptOpen.value || requestingCapturePermission.value || !chapter.value) return
  const book = currentBook.value
  await refreshCaptureStatus(true)
  if (currentBook.value?.id !== book?.id || !chapter.value || changingMode.value ||
    capturePromptOpen.value || requestingCapturePermission.value) return
  if (captureStatus.value === 'required' && !capturePromptShown && (focusContent || document.hasFocus())) {
    capturePromptShown = true
    capturePromptOpen.value = true
  } else {
    await changeReaderMode('compact', focusContent)
  }
}

async function requestCapturePermission(): Promise<boolean> {
  if (requestingCapturePermission.value) return false
  requestingCapturePermission.value = true
  capturePromptShown = true
  settingsOpen.value = false
  try {
    const status = await refreshCaptureStatus(true)
    if (status === 'granted') return true
    if (status !== 'required') {
      throw new Error('无法检查屏幕录制权限。')
    }
    if (!capturePermissionRequested) {
      await invoke<boolean>('request_reader_capture_permission')
      capturePermissionRequested = true
      if (await refreshCaptureStatus(true) === 'granted') return true
    }
    await invoke('open_reader_capture_settings')
    if (captureStatus.value === 'granted') return true
    notify(captureSetupNotice, [
      '在系统设置中启用「纸间书架」的录屏权限，然后退出并重新打开应用。',
      '可从「阅读排版」再次打开录屏权限设置。',
    ], true)
    return false
  } catch (error) {
    notify('无法打开授权设置', [errorText(error)], true)
    return false
  } finally {
    requestingCapturePermission.value = false
  }
}

async function confirmCompactReader(authorize: boolean) {
  const bookId = currentBook.value?.id
  capturePromptOpen.value = false
  if (authorize && !await requestCapturePermission()) return
  if (currentBook.value?.id === bookId) await changeReaderMode('compact')
}

async function openBook(book: BookSummary) {
  currentBook.value = book
  chapter.value = null
  chapterError.value = ''
  chapterLoading.value = true
  readingState.value = { bookmarks: [] }
  latestPosition = null
  readerTab.value = 'contents'
  sidebarOpen.value = true
  const ticket = ++openRequest
  try {
    const state = await invoke<ReaderState>('get_state', { bookId: book.id })
    if (ticket !== openRequest) return
    readingState.value = state
    const position = state.position ?? book.position
    await loadChapter(Math.max(0, Math.min(book.chapterCount - 1, position?.chapterIndex ?? 0)), position ?? undefined)
  } catch (error) {
    if (ticket !== openRequest) return
    chapterError.value = errorText(error)
    chapterLoading.value = false
  }
}

async function loadChapter(index: number, anchor?: Position, compactLastLine = false, focusContent = true) {
  const book = currentBook.value
  if (!book || index < 0 || index >= book.chapterCount) return
  flushPosition()
  const ticket = ++openRequest
  chapterLoading.value = true
  chapter.value = null
  chapterError.value = ''
  compactLines.value = []
  compactLayoutChapter = null
  latestPosition = null
  initialRestore = null
  chapterIndex.value = index
  chapterPercent.value = 0
  try {
    const content = await invoke<ChapterContent>('open_chapter', { bookId: book.id, chapterIndex: index })
    if (ticket !== openRequest) return
    chapter.value = content
    chapterLoading.value = false
    await nextTick()
    if (ticket !== openRequest) return
    const position = anchor?.chapterIndex === index ? anchor : { chapterIndex: index, paragraphIndex: 0, offsetRatio: 0 }
    if (readingMode.value === 'compact') {
      latestPosition = position
      rebuildCompactLines(position, compactLastLine)
      selectCompactLine(compactLineIndex.value)
      if (focusContent) compactViewport.value?.focus({ preventScroll: true })
    } else {
      initialRestore = { position, expires: performance.now() + 1400 }
      scrollToPosition(position)
      if (focusContent) readerScroll.value?.focus({ preventScroll: true })
    }
    flushPosition()
  } catch (error) {
    if (ticket !== openRequest) return
    chapterError.value = errorText(error)
    chapterLoading.value = false
  }
}

function closeReader() {
  flushPosition()
  ++openRequest
  stopBackdropSampling()
  resetCompactAppearance()
  currentBook.value = null
  chapter.value = null
  compactLines.value = []
  compactLayoutChapter = null
  latestPosition = null
  initialRestore = null
  settingsOpen.value = false
}

async function changeSettings(delta: Partial<ReaderSettings>) {
  const position = latestPosition ?? measurePosition()
  settings.value = { ...settings.value, ...delta }
  localStorage.setItem('paper-shelf-reader', JSON.stringify(settings.value))
  await nextTick()
  if (position && position.chapterIndex === chapterIndex.value) scrollToPosition(position)
}

async function addBookmark() {
  const book = currentBook.value
  const position = latestPosition ?? measurePosition()
  if (!book || !position || bookmarkBusy.value) return
  const block = chapter.value?.blocks[position.paragraphIndex]
  const excerpt = (readingMode.value === 'compact' ? compactText.value : block?.text)?.replace(/\s+/g, ' ').trim()
  const label = excerpt ? Array.from(excerpt).slice(0, 34).join('') : chapter.value?.title ?? book.title
  bookmarkBusy.value = true
  try {
    const bookmark = await invoke<Bookmark>('add_bookmark', { bookId: book.id, position, label })
    if (currentBook.value?.id === book.id) {
      const existing = readingState.value.bookmarks.filter(item => item.id !== bookmark.id)
      readingState.value.bookmarks = [bookmark, ...existing]
    }
    notify('已添加书签')
  } catch (error) {
    notify('无法添加书签', [errorText(error)], true)
  } finally {
    bookmarkBusy.value = false
  }
}

async function removeBookmark(bookmark: Bookmark) {
  const book = currentBook.value
  if (!book) return
  try {
    await invoke('remove_bookmark', { bookId: book.id, bookmarkId: bookmark.id })
    if (currentBook.value?.id === book.id) {
      readingState.value.bookmarks = readingState.value.bookmarks.filter(item => item.id !== bookmark.id)
    }
    notify('书签已移除')
  } catch (error) {
    notify('无法移除书签', [errorText(error)], true)
  }
}

function chapterTitle(book: BookSummary, index: number): string {
  return book.chapters[index]?.title || `第 ${index + 1} 章`
}

function showBookmark(bookmark: Bookmark) {
  if (chapter.value && bookmark.position.chapterIndex === chapterIndex.value) {
    initialRestore = null
    scrollToPosition(bookmark.position)
    flushPosition()
  } else {
    void loadChapter(bookmark.position.chapterIndex, bookmark.position)
  }
}

function blocksGlobalShortcut(): boolean {
  return destroyed || shortcutSettingsOpen.value || capturePromptOpen.value ||
    requestingCapturePermission.value || Boolean(confirmBook.value) || importing.value
}

async function dispatchNativeShortcut(action: ShortcutAction) {
  if (blocksGlobalShortcut()) return
  if (readingMode.value === 'compact' &&
    (action === 'previous' || action === 'next' || action === 'addBookmark' ||
      action === 'resizeNarrower' || action === 'resizeWider' ||
      action === 'openCompactTypography' || action === 'cycleCompactAppearance')) {
    if (!await invoke<boolean>('is_reader_window_visible') || readingMode.value !== 'compact' || blocksGlobalShortcut()) return
  }
  handleShortcut(action, true)
}

async function showShortcutInterface(action: ShortcutInterface, fromGlobal: boolean) {
  if (fromGlobal) {
    // These commands deliberately open UI. Normalize the compact window first.
    if (action === 'openSettings' && readingMode.value === 'compact') {
      await changeReaderMode('normal', false)
      if (readingMode.value === 'compact' || blocksGlobalShortcut()) return
    }
    try {
      await invoke('focus_reader_window')
    } catch (error) {
      notify('无法打开纸间书架窗口', [errorText(error)], true)
      return
    }
    if (blocksGlobalShortcut()) return
  }
  switch (action) {
    case 'importBooks':
      if (readingMode.value !== 'compact') await importBooks()
      break
    case 'searchLibrary':
      searchBox.value?.focus()
      searchBox.value?.select()
      break
    case 'openSettings':
      await openShortcutSettings()
      break
  }
}

function handleShortcut(action: ShortcutAction, fromGlobal = false): boolean {
  const mode = readingMode.value
  const book = currentBook.value
  switch (action) {
    case 'importBooks':
      if (mode === 'compact') return false
      void showShortcutInterface(action, fromGlobal)
      return true
    case 'searchLibrary':
      if (book) return false
      void showShortcutInterface(action, fromGlobal)
      return true
    case 'openSettings':
      void showShortcutInterface(action, fromGlobal)
      return true
    case 'addBookmark':
      if (!book) return false
      void addBookmark()
      return true
    case 'toggleImmersive':
      if (!book || mode === 'compact') return false
      void changeReaderMode(mode === 'immersive' ? 'normal' : 'immersive', !fromGlobal)
      return true
    case 'toggleCompact':
      if (!book) return false
      if (mode === 'compact') void changeReaderMode('normal', !fromGlobal)
      else void openCompactReader(!fromGlobal)
      return true
    case 'previous':
    case 'next': {
      if (!book || changingMode.value) return false
      const direction = action === 'previous' ? -1 : 1
      if (mode === 'compact') stepCompactLine(direction, !fromGlobal)
      else if (!chapterLoading.value && !settingsOpen.value) {
        void loadChapter(chapterIndex.value + direction, undefined, false, !fromGlobal)
      }
      return true
    }
    case 'resizeNarrower':
    case 'resizeWider':
      if (mode !== 'compact') return false
      void resizeCompactWindow(action === 'resizeNarrower' ? -72 : 72)
      return true
    case 'openCompactTypography':
      if (mode !== 'compact' || changingMode.value || compactMenuOpen) return false
      void openCompactAppearanceMenu(true)
      return true
    case 'cycleCompactAppearance':
      if (mode !== 'compact' || changingMode.value || compactMenuOpen) return false
      applyCompactAppearance(
        { type: 'mode', value: nextCompactAppearanceMode[compactAppearance.value.mode] }, displayedCompactPalette(),
      )
      return true
    case 'exitMode':
      if (mode !== 'normal') void changeReaderMode('normal', !fromGlobal)
      else if (book) closeReader()
      else if (query.value) query.value = ''
      else return false
      return true
    case 'temporaryHide':
    case 'togglePermanentHide':
      if (mode !== 'compact' || fromGlobal) return false
      void invoke('run_reader_hide_action', { permanent: action === 'togglePermanentHide' })
        .catch(error => notify('无法隐藏悬浮条', [errorText(error)], true))
      return true
    case 'quit':
      if (!('__TAURI_INTERNALS__' in window) || (!fromGlobal && shortcutSettings.value.shortcuts.quit.modifier)) return false
      void getCurrentWindow().close().catch(error => notify('无法退出纸间书架', [errorText(error)], true))
      return true
  }
}

function keydown(event: KeyboardEvent) {
  if (shortcutSettingsOpen.value || event.defaultPrevented || event.isComposing) return
  const hasModifier = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey
  const escape = event.code === 'Escape' && !hasModifier
  if (capturePromptOpen.value || confirmBook.value) {
    if (escape) {
      event.preventDefault()
      if (capturePromptOpen.value) capturePromptOpen.value = false
      else if (!deleting.value) confirmBook.value = null
    }
    return
  }
  if (escape && (bookMenu.value || settingsOpen.value)) {
    event.preventDefault()
    if (bookMenu.value) bookMenu.value = ''
    else settingsOpen.value = false
    return
  }
  const target = event.target instanceof Element ? event.target : null
  const action = shortcutActionForEvent(event, shortcutSettings.value)
  if (action && registeredShortcuts.value.has(action) && !compatibilityBindings.value[action]) {
    event.preventDefault()
    return
  }
  if (target?.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])') &&
      (action !== 'searchLibrary' || target !== searchBox.value || !hasModifier || event.shiftKey)) return
  if (action && (!event.repeat || action === 'previous' || action === 'next') && handleShortcut(action)) {
    event.preventDefault()
    return
  }
  if (currentBook.value && readingMode.value !== 'compact' && !hasModifier && !settingsOpen.value &&
      !target?.closest('button') && ['ArrowDown', 'ArrowUp', 'PageUp', 'PageDown', 'Home', 'End', 'Space'].includes(event.code)) {
    noteUserScrollIntent()
  }
}

function handleVisibility() {
  if (document.visibilityState === 'hidden') {
    flushPosition()
  } else {
    recheckCaptureStatus()
  }
}

function recheckCaptureStatus() {
  void refreshCaptureStatus(true)
  startBackdropSampling()
}

function onResize() {
  window.cancelAnimationFrame(resizeFrame)
  resizeFrame = window.requestAnimationFrame(() => {
    if (changingMode.value) return
    if (readingMode.value === 'compact') rebuildCompactLines()
    else if (latestPosition && chapter.value) scrollToPosition(latestPosition)
  })
}

watch(compactViewport, viewport => {
  compactResizeObserver?.disconnect()
  if (viewport) {
    compactResizeObserver = new ResizeObserver(onResize)
    compactResizeObserver.observe(viewport)
  }
})

watch([compactFontSize, compactFontFamily], () => {
  if (readingMode.value === 'compact') rebuildCompactLines()
}, { flush: 'post' })

watch(() => currentBook.value !== null, syncNativeShortcutContext)

onMounted(() => {
  void refreshLibrary()
  void refreshCaptureStatus()
  shortcutSettingsLoad = loadShortcutSettings()
  window.addEventListener('keydown', keydown)
  window.addEventListener('resize', onResize)
  window.addEventListener('focus', recheckCaptureStatus)
  document.addEventListener('visibilitychange', handleVisibility)
  if ('__TAURI_INTERNALS__' in window) {
    void startNativeShortcuts()
    const appWindow = getCurrentWindow()
    void appWindow.onCloseRequested(async event => {
      event.preventDefault()
      flushPosition()
      await Promise.all(saveQueue.values())
      await appWindow.destroy()
    }).then(unlisten => {
      if (destroyed) unlisten()
      else closeUnlisten = unlisten
    }).catch(error => console.error('监听窗口关闭失败', error))
  }
})

onBeforeUnmount(() => {
  destroyed = true
  flushPosition()
  stopBackdropSampling()
  compactResizeObserver?.disconnect()
  closeUnlisten?.()
  nativeShortcutUnlisteners.forEach(unlisten => unlisten())
  window.clearTimeout(noticeTimer)
  window.cancelAnimationFrame(resizeFrame)
  window.removeEventListener('keydown', keydown)
  window.removeEventListener('resize', onResize)
  window.removeEventListener('focus', recheckCaptureStatus)
  document.removeEventListener('visibilitychange', handleVisibility)
})
</script>

<template>
  <div class="app-shell" :data-theme="currentBook ? settings.theme : 'library'"
    :data-mode="readingMode" @click="bookMenu = ''">
    <template v-if="!currentBook">
      <header class="app-bar">
        <div class="wordmark">
          <span class="brand-icon"><Icon name="book" :size="20" /></span>
          <span>纸间书架</span>
        </div>
        <div class="header-actions">
          <label class="search-field">
            <Icon name="search" :size="16" />
            <input ref="searchBox" v-model="query" type="search" placeholder="搜索书名或作者" aria-label="搜索书架"
              :aria-keyshortcuts="ariaKeyLabel('searchLibrary')" />
            <kbd v-if="!query">{{ keyLabel('searchLibrary') }}</kbd>
          </label>
          <button class="primary-button" type="button" :disabled="importing" :title="shortcutTitle('导入书籍', 'importBooks')"
            :aria-keyshortcuts="ariaKeyLabel('importBooks')" @click="importBooks()">
            <Icon name="plus" :size="16" />{{ importing ? '正在导入' : '导入书籍' }}
          </button>
          <button class="icon-button shortcut-settings-trigger" type="button" aria-haspopup="dialog" aria-label="快捷键设置"
            :title="shortcutTitle('快捷键设置', 'openSettings')" :aria-keyshortcuts="ariaKeyLabel('openSettings')"
            @click="openShortcutSettings">
            <Icon name="keyboard" :size="20" />
          </button>
        </div>
      </header>
      <main class="library-scroll">
        <div class="library-inner">
          <section v-if="recentBook && !query" class="resume-card">
            <div class="resume-art"><BookCover :book="recentBook" /></div>
            <div class="resume-copy">
              <div class="resume-label"><Icon name="clock" :size="14" /> 最近阅读</div>
              <h2>{{ recentBook.title }}</h2>
              <p>{{ chapterTitle(recentBook, recentBook.position?.chapterIndex ?? 0) }}</p>
            </div>
            <button class="resume-button" type="button" @click="openBook(recentBook)">
              继续阅读 <Icon name="right" :size="16" />
            </button>
          </section>
          <section class="shelf-section" aria-labelledby="shelf-title">
            <div class="section-heading">
              <div class="section-name">
                <h1 id="shelf-title">本地书架</h1>
                <span v-if="books.length" class="book-count">{{ visibleBooks.length }} 本</span>
              </div>
              <div class="layout-toggle" aria-label="书架视图" v-if="books.length">
                <button class="icon-button" type="button" :aria-pressed="!listMode" title="封面视图"
                  aria-label="封面视图" @click="setListMode(false)"><Icon name="grid" :size="17" /></button>
                <button class="icon-button" type="button" :aria-pressed="listMode" title="列表视图"
                  aria-label="列表视图" @click="setListMode(true)"><Icon name="list" :size="18" /></button>
              </div>
            </div>
            <div v-if="loadingLibrary" class="message-panel" role="status">正在打开书架…</div>
            <div v-else-if="libraryError" class="message-panel" role="alert">
              <p>无法载入本地书架</p><p class="message-detail">{{ libraryError }}</p>
              <button class="secondary-button" type="button" @click="refreshLibrary">重试</button>
            </div>
            <div v-else-if="!books.length" class="empty-shelf">
              <div class="empty-drawing" aria-hidden="true">
                <div class="drawing-arch"></div>
                <div class="drawing-shelf"></div>
                <i class="drawing-book drawing-book-earth"></i>
                <i class="drawing-book drawing-book-green"></i>
                <i class="drawing-book drawing-book-ivory"></i>
                <i class="drawing-book drawing-book-wine"></i>
                <i class="drawing-spark drawing-spark-left"></i>
                <i class="drawing-spark drawing-spark-right"></i>
              </div>
              <h2>书架还是空的</h2>
              <p>导入 Mac 上的 TXT 或 EPUB，开始阅读。</p>
              <button class="primary-button" type="button" :disabled="importing" @click="importBooks()">
                <Icon name="plus" :size="16" /> {{ importing ? '正在导入' : '导入第一本书' }}
              </button>
            </div>
            <div v-else-if="!visibleBooks.length" class="message-panel">
              <Icon name="search" :size="25" /><p>没有找到匹配的书</p>
              <button class="secondary-button" type="button" @click="query = ''">清除搜索</button>
            </div>
            <ul v-else class="book-list" :class="{ 'as-rows': listMode }">
              <li v-for="book in visibleBooks" :key="book.id" class="book-item">
                <button class="book-open" type="button" :aria-label="`阅读${book.title}`" @click="openBook(book)">
                  <div class="book-visual"><BookCover :book="book" /></div>
                  <span class="book-info">
                    <span class="book-name">{{ book.title }}</span>
                    <span class="book-caption">{{ book.author || book.format.toUpperCase() }}<template v-if="listMode && book.author"> · {{ book.format.toUpperCase() }}</template></span>
                  </span>
                </button>
                <div class="book-menu-wrap" @click.stop>
                  <button class="icon-button book-menu-button" type="button" :aria-label="`${book.title}的操作`"
                    :aria-expanded="bookMenu === book.id" title="书籍操作" @click="bookMenu = bookMenu === book.id ? '' : book.id">
                    <Icon name="more" :size="17" />
                  </button>
                  <div v-if="bookMenu === book.id" class="book-menu">
                    <button class="danger-text" type="button" @click="confirmBook = book; bookMenu = ''">
                      <Icon name="trash" :size="17" /> 从书架移除
                    </button>
                  </div>
                </div>
              </li>
            </ul>
          </section>
        </div>
      </main>
    </template>

    <main v-else-if="readingMode === 'compact'" ref="compactPanel" class="compact-reader" :style="compactStyle"
      aria-label="摸鱼模式" @mousedown="dragCompactWindow" @wheel="onCompactWheel"
      @contextmenu.prevent.stop="openCompactAppearanceMenu()">
      <div ref="compactViewport" class="compact-text" tabindex="0" aria-live="polite" :title="compactHelp">
        {{ chapterLoading ? '正在打开章节…' : chapterError ? '无法打开章节' : compactText || '本章没有可显示的文字' }}
      </div>
      <div class="compact-resize-edge" aria-hidden="true" title="拖动调整宽度"
        @mousedown.stop.prevent @pointerdown.prevent="startCompactResize" />
    </main>

    <template v-else>
      <header v-if="readingMode === 'normal'" class="app-bar reader-bar">
        <button type="button" class="reader-back" :title="shortcutTitle('返回书架', 'exitMode')"
          :aria-keyshortcuts="ariaKeyLabel('exitMode')" @click="closeReader">
          <Icon name="back" :size="18" /> 书架
        </button>
        <div class="current-title" :title="currentBook.title">{{ currentBook.title }}</div>
        <div class="header-actions reader-toolbar">
          <button class="icon-button" type="button" aria-label="切换目录侧栏" title="目录与书签"
            :aria-pressed="sidebarOpen" @click="sidebarOpen = !sidebarOpen; onResize()"><Icon name="contents" :size="19" /></button>
          <button class="icon-button" type="button" aria-label="添加书签" :title="shortcutTitle('添加书签', 'addBookmark')"
            :aria-keyshortcuts="ariaKeyLabel('addBookmark')" :disabled="!chapter || bookmarkBusy"
            @click="addBookmark"><Icon name="markAdd" :size="20" /></button>
          <button class="icon-button" type="button" aria-label="沉浸阅读" :title="shortcutTitle('沉浸阅读', 'toggleImmersive')"
            :aria-keyshortcuts="ariaKeyLabel('toggleImmersive')" :disabled="!chapter || changingMode"
            @click="changeReaderMode('immersive')">
            <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65"
              stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5" />
            </svg>
          </button>
          <button class="icon-button" type="button" aria-label="摸鱼模式" :title="shortcutTitle('摸鱼模式', 'toggleCompact')"
            :aria-keyshortcuts="ariaKeyLabel('toggleCompact')" :disabled="!chapter || changingMode" @click="openCompactReader()">
            <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65"
              stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <rect x="3.5" y="7.5" width="17" height="9" rx="2.5" />
              <path d="M7.7 12h8.6" />
            </svg>
          </button>
          <div class="settings-wrapper">
            <button class="icon-button" type="button" aria-label="阅读排版" title="阅读排版"
              :aria-expanded="settingsOpen" @click="settingsOpen = !settingsOpen"><Icon name="font" :size="22" /></button>
            <div v-if="settingsOpen" class="settings-panel">
              <div class="settings-row">
                <span>字号</span>
                <div class="settings-stepper">
                  <button class="icon-button" type="button" aria-label="减小字号" :disabled="settings.size <= 15"
                    @click="changeSettings({ size: settings.size - 1 })"><Icon name="minus" :size="14" /></button>
                  <output>{{ settings.size }}</output>
                  <button class="icon-button" type="button" aria-label="增大字号" :disabled="settings.size >= 32"
                    @click="changeSettings({ size: settings.size + 1 })"><Icon name="plus" :size="14" /></button>
                </div>
              </div>
              <div class="settings-row">
                <span>字体</span>
                <div class="settings-choice">
                  <button type="button" :aria-pressed="settings.face === 'serif'" @click="changeSettings({ face: 'serif' })">衬线</button>
                  <button type="button" :aria-pressed="settings.face === 'sans'" @click="changeSettings({ face: 'sans' })">无衬线</button>
                </div>
              </div>
              <div class="settings-row">
                <span>主题</span>
                <div class="theme-options">
                  <button class="theme-swatch theme-paper" type="button" aria-label="纸色主题" title="纸色"
                    :aria-pressed="settings.theme === 'paper'" @click="changeSettings({ theme: 'paper' })"></button>
                  <button class="theme-swatch theme-white" type="button" aria-label="白色主题" title="白色"
                    :aria-pressed="settings.theme === 'white'" @click="changeSettings({ theme: 'white' })"></button>
                  <button class="theme-swatch theme-night" type="button" aria-label="夜间主题" title="夜间"
                    :aria-pressed="settings.theme === 'night'" @click="changeSettings({ theme: 'night' })"></button>
                </div>
              </div>
              <button v-if="captureStatus === 'required'" type="button" class="capture-settings-button"
                :disabled="requestingCapturePermission" @click="requestCapturePermission">录屏权限设置</button>
            </div>
          </div>
          <button class="icon-button shortcut-settings-trigger" type="button" aria-haspopup="dialog" aria-label="快捷键设置"
            :title="shortcutTitle('快捷键设置', 'openSettings')" :aria-keyshortcuts="ariaKeyLabel('openSettings')"
            @click="openShortcutSettings">
            <Icon name="keyboard" :size="20" />
          </button>
        </div>
      </header>

      <div class="reader-layout" :class="{ 'sidebar-closed': !sidebarOpen || readingMode === 'immersive' }">
        <aside v-if="sidebarOpen && readingMode === 'normal'" class="reader-sidebar" aria-label="目录与书签">
          <div class="reader-book">
            <BookCover :book="currentBook" />
            <div><strong>{{ currentBook.title }}</strong><span>{{ currentBook.author || currentBook.format.toUpperCase() }}</span></div>
          </div>
          <div class="reader-tabs" aria-label="目录与书签">
            <button type="button" :aria-pressed="readerTab === 'contents'" @click="readerTab = 'contents'">目录</button>
            <button type="button" :aria-pressed="readerTab === 'bookmarks'" @click="readerTab = 'bookmarks'">书签
              <span v-if="readingState.bookmarks.length">{{ readingState.bookmarks.length }}</span>
            </button>
          </div>
          <nav v-if="readerTab === 'contents'" class="reader-navigation" aria-label="章节">
            <button v-for="(item, index) in currentBook.chapters" :key="index" class="chapter-link" type="button"
              :aria-current="index === chapterIndex ? 'location' : undefined" @click="loadChapter(index)">
              <span>{{ item.title }}</span>
            </button>
          </nav>
          <div v-else class="reader-navigation bookmark-navigation">
            <p v-if="!readingState.bookmarks.length" class="no-bookmarks">按 {{ keyLabel('addBookmark') }} 标记当前位置。</p>
            <div v-for="mark in readingState.bookmarks" :key="mark.id" class="bookmark-item">
              <button type="button" class="bookmark-link" @click="showBookmark(mark)">
                <Icon name="bookmark" :size="16" />
                <span><strong>{{ mark.label }}</strong><small>{{ chapterTitle(currentBook, mark.position.chapterIndex) }}</small></span>
              </button>
              <button class="icon-button bookmark-remove" type="button" aria-label="移除书签" title="移除书签"
                @click="removeBookmark(mark)"><Icon name="close" :size="13" /></button>
            </div>
          </div>
        </aside>
        <main class="reader-main" :style="readerStyle" aria-label="阅读正文">
          <div ref="readerScroll" class="reader-scroll" tabindex="0" aria-label="章节正文"
            @scroll.passive="trackScroll" @wheel.passive="noteUserScrollIntent" @pointerdown="noteUserScrollIntent">
            <div v-if="chapterLoading" class="reader-message" role="status">正在打开章节…</div>
            <div v-else-if="chapterError" class="reader-message" role="alert">
              <p>无法打开章节</p><p class="message-detail">{{ chapterError }}</p>
              <button class="secondary-button" type="button" @click="loadChapter(chapterIndex)">重试</button>
            </div>
            <article v-else-if="chapter" class="reader-page">
              <header class="chapter-heading">
                <div v-if="currentBook.chapterCount > 1" class="chapter-kicker">第 {{ chapterIndex + 1 }} / {{ currentBook.chapterCount }} 章</div>
                <h1>{{ chapter.title || chapterTitle(currentBook, chapterIndex) }}</h1>
                <div class="heading-rule" aria-hidden="true"></div>
              </header>
              <div class="chapter-body">
                <template v-for="(block, index) in chapter.blocks" :key="index">
                  <figure v-if="block.type === 'image'" :data-reader-block="index">
                    <img :src="block.src ?? undefined" :alt="block.alt ?? ''" @load="onImageLoaded" />
                  </figure>
                  <component v-else :is="block.type === 'heading' ? (block.level === 3 ? 'h3' : 'h2') : block.type === 'quote' ? 'blockquote' : 'p'"
                    :data-reader-block="index">
                    <span v-if="block.html" v-html="block.html"></span>
                    <template v-else>{{ block.text }}</template>
                  </component>
                </template>
                <p v-if="!chapter.blocks.length" class="message-detail">此章节没有可显示的正文。</p>
              </div>
                <div v-if="readingMode === 'normal' && chapterIndex + 1 < currentBook.chapterCount" class="chapter-end">
                <button class="secondary-button" type="button" @click="loadChapter(chapterIndex + 1)">
                  下一章 <Icon name="right" :size="15" />
                </button>
              </div>
            </article>
          </div>
          <footer v-if="readingMode === 'normal'" class="reader-footer">
            <div class="reading-progress" :aria-label="`全书进度 ${currentBookPercent}%`">
              <span class="progress-track"><span :style="{ width: `${currentBookPercent}%` }"></span></span>
              <span>{{ currentBookPercent }}%</span>
            </div>
            <div class="chapter-controls">
              <button class="icon-button" type="button" :title="shortcutTitle('上一章', 'previous')" aria-label="上一章"
                :aria-keyshortcuts="ariaKeyLabel('previous')" :disabled="chapterIndex === 0 || chapterLoading"
                @click="loadChapter(chapterIndex - 1)"><Icon name="left" :size="16" /></button>
              <button class="icon-button" type="button" :title="shortcutTitle('下一章', 'next')" aria-label="下一章"
                :aria-keyshortcuts="ariaKeyLabel('next')" :disabled="chapterIndex + 1 >= currentBook.chapterCount || chapterLoading"
                @click="loadChapter(chapterIndex + 1)"><Icon name="right" :size="16" /></button>
            </div>
          </footer>
        </main>
      </div>
    </template>

    <div v-if="capturePromptOpen" class="dialog-overlay" @click.self="capturePromptOpen = false">
      <section class="confirm-dialog" role="dialog" aria-modal="true" aria-labelledby="capture-heading">
        <h2 id="capture-heading">让悬浮条匹配周围的外观</h2>
        <p>启用屏幕录制权限后，应用只在本机分析悬浮条背后的底色、文字颜色和字号。</p>
        <p>在「系统设置」的「隐私与安全性」中打开「屏幕与系统音频录制」，启用「纸间书架」。完成后退出并重新打开应用，再进入摸鱼模式。</p>
        <div class="dialog-actions">
          <button class="secondary-button compact-permission-skip" type="button"
            @click="confirmCompactReader(false)">使用阅读主题</button>
          <button class="primary-button compact-permission-authorize" type="button"
            @click="confirmCompactReader(true)">前往授权</button>
        </div>
      </section>
    </div>

    <div v-if="confirmBook" class="dialog-overlay" @click.self="!deleting && (confirmBook = null)">
      <section class="confirm-dialog" role="alertdialog" aria-modal="true" aria-labelledby="confirm-heading">
        <h2 id="confirm-heading">移除「{{ confirmBook.title }}」？</h2>
        <p>书架副本、书签和进度会一并移除。导入前的文件仍保存在原位置。</p>
        <div class="dialog-actions">
          <button class="secondary-button" type="button" :disabled="deleting" @click="confirmBook = null">取消</button>
          <button class="danger-button" type="button" :disabled="deleting" @click="removeBook">{{ deleting ? '正在移除' : '移除' }}</button>
        </div>
      </section>
    </div>

    <ShortcutSettingsDialog v-if="shortcutSettingsOpen" :settings="shortcutSettings" :saving="shortcutSettingsSaving"
      :conflicts="shortcutConflicts" :compatibility-bindings="compatibilityBindings"
      :error="shortcutSettingsError" @save="saveShortcutSettings" @close="closeShortcutSettings" />

    <aside v-if="notice && (readingMode === 'normal' || (readingMode === 'immersive' && notice.error))" class="toast" :class="{ 'toast-error': notice.error }"
      :role="notice.error ? 'alert' : 'status'">
      <Icon :name="notice.error ? 'alert' : 'check'" :size="20" />
      <div><strong>{{ notice.text }}</strong>
        <ul v-if="notice.details.length"><li v-for="(detail, index) in notice.details" :key="index">{{ detail }}</li></ul>
      </div>
      <button class="icon-button" type="button" aria-label="关闭提示" @click="notice = null"><Icon name="close" :size="15" /></button>
    </aside>
  </div>
</template>
