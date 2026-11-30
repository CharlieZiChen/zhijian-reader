import defaults from './defaultShortcuts.json'

export const shortcutActions = [
  'importBooks', 'searchLibrary', 'openSettings', 'addBookmark',
  'toggleImmersive', 'toggleCompact', 'previous', 'next', 'resizeNarrower',
  'resizeWider', 'exitMode', 'temporaryHide', 'togglePermanentHide', 'quit',
] as const

export type ShortcutAction = typeof shortcutActions[number]
export type ShortcutModifier = 'alt' | 'control' | 'meta' | 'shift'

export interface ShortcutBinding {
  modifier: ShortcutModifier | null
  key: string
}

export interface ShortcutSettingsData {
  shortcuts: Record<ShortcutAction, ShortcutBinding>
  temporaryHideSeconds: number
}

export const shortcutNames: Record<ShortcutAction, string> = {
  importBooks: '导入书籍',
  searchLibrary: '搜索书架',
  openSettings: '打开设置',
  addBookmark: '添加书签',
  toggleImmersive: '切换沉浸阅读',
  toggleCompact: '切换摸鱼模式',
  previous: '上一章或上一行',
  next: '下一章或下一行',
  resizeNarrower: '缩窄悬浮条',
  resizeWider: '加宽悬浮条',
  exitMode: '退出阅读模式或返回书架',
  temporaryHide: '临时隐藏',
  togglePermanentHide: '永久隐藏或恢复',
  quit: '退出纸间书架',
}

export const temporaryHideDuration = { min: 1, max: 3600 } as const

const modifierKeys = {
  alt: 'altKey',
  control: 'ctrlKey',
  meta: 'metaKey',
  shift: 'shiftKey',
} as const

const modifierSymbols: Record<ShortcutModifier, string> = {
  alt: '⌥', control: '⌃', meta: '⌘', shift: '⇧',
}

const specialKeys: Record<string, string> = {
  Comma: ',', Period: '.', Slash: '/', Semicolon: ';', Quote: "'",
  BracketLeft: '[', BracketRight: ']', Backslash: '\\', Backquote: '`',
  Minus: '−', Equal: '=', Escape: 'Esc', Backspace: '⌫',
  Space: '空格', Enter: '↩', Tab: '⇥', Delete: '⌦',
  Home: 'Home', End: 'End', PageUp: 'Page Up', PageDown: 'Page Down', Insert: 'Insert',
  ArrowLeft: '←', ArrowRight: '→', ArrowUp: '↑', ArrowDown: '↓',
}

const functionKey = /^F(?:[1-9]|1[0-2])$/
const letterOrDigit = /^(?:Key[A-Z]|Digit[0-9])$/

export function copyShortcutSettings(settings: ShortcutSettingsData): ShortcutSettingsData {
  const shortcuts = {} as ShortcutSettingsData['shortcuts']
  for (const action of shortcutActions) shortcuts[action] = { ...settings.shortcuts[action] }
  return { shortcuts, temporaryHideSeconds: settings.temporaryHideSeconds }
}

export function defaultShortcutSettings(): ShortcutSettingsData {
  return copyShortcutSettings(defaults as ShortcutSettingsData)
}

export function sameShortcut(a: ShortcutBinding, b: ShortcutBinding): boolean {
  return a.modifier === b.modifier && a.key === b.key
}

export function shortcutBindingFromEvent(event: KeyboardEvent): ShortcutBinding | undefined {
  const pressed = (Object.keys(modifierKeys) as ShortcutModifier[]).filter(modifier => event[modifierKeys[modifier]])
  if (pressed.length > 1) return
  const modifier = pressed[0] ?? null
  const key = event.code
  if (functionKey.test(key) || (modifier && (letterOrDigit.test(key) || Object.hasOwn(specialKeys, key)))) {
    return { modifier, key }
  }
}

export function shortcutActionForEvent(event: KeyboardEvent, settings: ShortcutSettingsData): ShortcutAction | undefined {
  if (event.isComposing) return
  const binding = shortcutBindingFromEvent(event)
  return binding && shortcutActions.find(action => sameShortcut(settings.shortcuts[action], binding))
}

function literalKey(code: string): string {
  return letterOrDigit.test(code) ? code.slice(-1) : code
}

export function shortcutLabel(binding: ShortcutBinding): string {
  return (binding.modifier ? modifierSymbols[binding.modifier] : '') + (specialKeys[binding.key] ?? literalKey(binding.key))
}

export function shortcutAriaLabel(binding: ShortcutBinding): string {
  const key = binding.key
  const namedKey = /^(?:Escape|Backspace|Space|Enter|Tab|Delete|Home|End|PageUp|PageDown|Insert|Arrow\w+)$/.test(key)
  const label = key === 'Minus' ? '-' : namedKey ? key : specialKeys[key] ?? literalKey(key)
  const modifier = binding.modifier
  return modifier ? modifier.charAt(0).toUpperCase() + modifier.slice(1) + '+' + label : label
}
