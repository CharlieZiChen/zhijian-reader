import type { Position, ReaderBlock } from './types'

export interface CompactLine {
  text: string
  paragraphIndex: number
  start: number
  end: number
  paragraphLength: number
}

type MeasureText = (text: string) => number

const graphemes = typeof Intl.Segmenter === 'function'
  ? new Intl.Segmenter(undefined, { granularity: 'grapheme' })
  : null
const leadingSpace = /^\s+$/u
const continuation = /^(?:\p{Mark}|\p{Emoji_Modifier}|[\u{E0020}-\u{E007F}])$/u
const regionalIndicator = /^\p{Regional_Indicator}$/u
const westernWord = /^[\p{Script=Latin}\p{Number}'’_-]/u
const openingPunctuation = /^[（(〔【《〈「『“‘［\[｛{]/u
const closingPunctuation = /^[，。！？；：、）》〉」』】〕”’）］\]｝},.!?;:%…]/u

let canvasContext: CanvasRenderingContext2D | null | undefined

function canvasMeasurer(font: string): MeasureText {
  if (canvasContext === undefined) canvasContext = document.createElement('canvas').getContext('2d')
  const context = canvasContext
  const fontSize = Number(font.match(/([\d.]+)px/u)?.[1] ?? 14)
  if (!context) return text => Array.from(text).length * fontSize
  context.font = `${fontSize}px sans-serif`
  context.font = font
  return text => context.measureText(text).width
}

function boundaries(text: string): number[] {
  const offsets = [0]
  if (graphemes) {
    for (const { segment, index } of graphemes.segment(text)) offsets.push(index + segment.length)
    return offsets
  }

  // Older WebKit can lack Segmenter. Keep combining marks, emoji and flags together there too.
  let previous = ''
  let indicators = 0
  for (const point of text) {
    const isIndicator = regionalIndicator.test(point)
    const end = offsets[offsets.length - 1]! + point.length
    if (offsets.length > 1 && (continuation.test(point) || point === '\u200D' ||
      previous === '\u200D' || (isIndicator && indicators % 2 === 1))) {
      offsets[offsets.length - 1] = end
    } else offsets.push(end)
    previous = point
    indicators = isIndicator ? indicators + 1 : 0
  }
  return offsets
}

function displayText(text: string): string {
  return text.trim().replace(/[ \t\f]+/gu, ' ')
}

function furthestFit(start: number, length: number, fits: (end: number) => boolean): number {
  let low = start + 1
  let step = 2
  let high = Math.min(length, start + step)
  while (high > low && fits(high)) {
    if (high === length) return length
    low = high
    step *= 2
    high = Math.min(length, start + step)
  }
  while (high - low > 1) {
    const middle = low + ((high - low) >>> 1)
    if (fits(middle)) low = middle
    else high = middle
  }
  return low
}

function naturalBreak(text: string, offsets: readonly number[], start: number, fit: number): number {
  if (fit === offsets.length - 1) return fit
  const minimum = start + Math.max(1, Math.ceil((fit - start) * 0.7))
  for (let end = fit; end >= minimum; end--) {
    const previous = text.slice(offsets[end - 1], offsets[end])
    const next = text.slice(offsets[end], offsets[end + 1])
    if (!openingPunctuation.test(previous) && !closingPunctuation.test(next) &&
      !(westernWord.test(previous) && westernWord.test(next))) return end
  }
  return fit
}

function layoutRun(lines: CompactLine[], text: string, runStart: number, paragraphIndex: number,
  paragraphLength: number, width: number, measure: MeasureText): void {
  const offsets = boundaries(text)
  const count = offsets.length - 1
  let start = 0
  while (start < count) {
    if (leadingSpace.test(text.slice(offsets[start], offsets[start + 1]))) {
      start++
      continue
    }
    const fit = furthestFit(start, count, end => measure(displayText(text.slice(offsets[start], offsets[end]))) <= width)
    const end = naturalBreak(text, offsets, start, fit)
    const value = displayText(text.slice(offsets[start], offsets[end]))
    if (value) lines.push({
      text: value,
      paragraphIndex,
      start: runStart + offsets[start]!,
      end: runStart + offsets[end]!,
      paragraphLength,
    })
    start = end
  }
}

export function layoutCompactLines(blocks: readonly ReaderBlock[], width: number, font: string,
  measureText?: MeasureText): CompactLine[] {
  if (!Number.isFinite(width) || width <= 0 || blocks.length === 0) return []
  const measure = measureText ?? canvasMeasurer(font)
  const lines: CompactLine[] = []
  for (const [paragraphIndex, block] of blocks.entries()) {
    const paragraph = block.type === 'image' ? block.alt?.trim() || '〔插图〕' : block.text ?? ''
    let from = 0
    for (const separator of paragraph.matchAll(/\r\n|[\r\n\u2028\u2029]/gu)) {
      layoutRun(lines, paragraph.slice(from, separator.index), from, paragraphIndex, paragraph.length, width, measure)
      from = separator.index! + separator[0].length
    }
    layoutRun(lines, paragraph.slice(from), from, paragraphIndex, paragraph.length, width, measure)
  }
  return lines
}

export function findCompactLine(lines: readonly CompactLine[], position: Position): number {
  if (lines.length === 0) return 0
  const ratio = Number.isFinite(position.offsetRatio) ? Math.max(0, Math.min(1, position.offsetRatio)) : 0
  const textOffset = typeof position.textOffset === 'number' && Number.isFinite(position.textOffset)
    ? Math.max(0, Math.trunc(position.textOffset)) : undefined
  let low = 0
  let high = lines.length
  while (low < high) {
    const middle = low + ((high - low) >>> 1)
    const line = lines[middle]!
    const offset = textOffset === undefined ? ratio * line.paragraphLength + 1e-6
      : Math.min(textOffset, line.paragraphLength)
    if (line.paragraphIndex < position.paragraphIndex ||
      (line.paragraphIndex === position.paragraphIndex && line.start <= offset)) {
      low = middle + 1
    } else high = middle
  }
  if (low > 0 && lines[low - 1]!.paragraphIndex === position.paragraphIndex) return low - 1
  return Math.min(low, lines.length - 1)
}

export function compactLinePosition(line: CompactLine, chapterIndex: number): Position {
  const textOffset = Math.max(0, Math.min(line.start, line.paragraphLength))
  return {
    chapterIndex,
    paragraphIndex: line.paragraphIndex,
    offsetRatio: line.paragraphLength > 0 ? textOffset / line.paragraphLength : 0,
    textOffset,
  }
}
