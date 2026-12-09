export type CompactAppearanceMode = 'auto' | 'typography' | 'appearance'

export type CompactTypography = { font: string; size: number }
export type CompactPalette = { background: string; foreground: string }

export type CompactAppearance = {
  mode: CompactAppearanceMode
  manual: CompactTypography | null
  palette: CompactPalette | null
}

export type CompactAppearanceAction =
  | { type: 'mode'; value: CompactAppearanceMode }
  | { type: 'size'; value: -1 | 1 }
  | { type: 'font'; value: string }

export const compactTypographyKey = 'paper-shelf-compact-typography'

export const nextCompactAppearanceMode: Record<CompactAppearanceMode, CompactAppearanceMode> = {
  auto: 'typography',
  typography: 'appearance',
  appearance: 'auto',
}

const validFont = (font: unknown): font is string =>
  typeof font === 'string' && font.length > 0 && font.length <= 128 && !/[\u0000-\u001f\u007f]/u.test(font)

export function manualCompactSize(size: number): number {
  return Math.max(11, Math.min(23, Math.round(size)))
}

export function readCompactTypography(stored: string | null): CompactTypography | null {
  if (!stored) return null
  try {
    const value = JSON.parse(stored) as Partial<CompactTypography> | null
    return value && validFont(value.font) && typeof value.size === 'number' && Number.isFinite(value.size)
      ? { font: value.font, size: manualCompactSize(value.size) } : null
  } catch {
    return null
  }
}

export function updateCompactAppearance(
  state: CompactAppearance,
  action: CompactAppearanceAction,
  automatic: CompactTypography,
  displayedPalette: CompactPalette | null,
): CompactAppearance {
  const manual = state.manual ?? { font: automatic.font, size: manualCompactSize(automatic.size) }
  if (action.type === 'mode') {
    const mode = action.value
    if (mode === state.mode) return state
    if (mode === 'auto') return { mode, manual: state.manual, palette: null }
    if (mode !== 'typography' && (mode !== 'appearance' || !displayedPalette)) return state
    return {
      mode,
      manual,
      palette: mode === 'appearance' ? displayedPalette : null,
    }
  }
  const next = action.type === 'font' && validFont(action.value) ? { ...manual, font: action.value }
    : action.type === 'size' && (action.value === -1 || action.value === 1)
      ? { ...manual, size: manualCompactSize(manual.size + action.value) } : null
  if (!next || (state.mode !== 'auto' && next.font === manual.font && next.size === manual.size)) return state
  return { ...state, mode: state.mode === 'auto' ? 'typography' : state.mode, manual: next }
}
