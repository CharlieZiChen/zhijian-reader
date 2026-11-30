<script setup lang="ts">
import { computed } from 'vue'
import type { BookSummary } from './types'

const props = defineProps<{ book: BookSummary }>()
const palettes = [
  ['#d9e0d3', '#6b7c71', '#233f38'],
  ['#e6c8bf', '#a4766a', '#542e2b'],
  ['#d9dbe6', '#797d93', '#33364d'],
  ['#ead7b6', '#a18a66', '#60432c'],
  ['#cddedb', '#748f89', '#204d4a'],
]
const coverColors = computed(() => {
  const seed = Array.from(props.book.title).reduce((hash, char) => hash + (char.codePointAt(0) ?? 0), 0)
  const [paper, edge, ink] = palettes[seed % palettes.length]!
  return { '--cover-paper': paper, '--cover-edge': edge, '--cover-ink': ink }
})
</script>

<template>
  <div class="book-cover" :style="coverColors" aria-hidden="true">
    <div class="book-cover-face">
      <img v-if="book.coverDataUrl" :src="book.coverDataUrl" alt="" draggable="false" />
      <div v-else class="generated-cover">
        <span class="cover-ornament"></span>
        <span class="cover-title">{{ book.title }}</span>
        <span v-if="book.author" class="cover-author">{{ book.author }}</span>
      </div>
    </div>
  </div>
</template>
