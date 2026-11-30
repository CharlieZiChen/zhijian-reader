<script setup lang="ts">
defineProps<{ name: string; size?: number }>()
</script>

<template>
  <svg :width="size ?? 20" :height="size ?? 20" viewBox="0 0 24 24" fill="none"
    stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"
    aria-hidden="true">
    <template v-if="name === 'book'">
      <path d="M12 21c-2-2-5-3-9-2V5c4-1 7 0 9 2 2-2 5-3 9-2v14c-4-1-7 0-9 2Z" />
      <path d="M12 7v14M6 9c1.2 0 2.3.25 3.1.7M6 12.2c1.2 0 2.3.25 3.1.7" />
    </template>
    <template v-else-if="name === 'shelf'">
      <rect x="4" y="4" width="4" height="15" rx="1" />
      <path d="M8 5h4a1 1 0 0 1 1 1v13M13 6l4.1-1.5 4 12.9-4.1 1.4L13 6ZM3 21h19" />
    </template>
    <template v-else-if="name === 'plus'"><path d="M12 5v14M5 12h14" /></template>
    <template v-else-if="name === 'search'"><circle cx="10.5" cy="10.5" r="5.75" /><path d="m15 15 4.25 4.25" /></template>
    <template v-else-if="name === 'back'"><path d="m10 5-7 7 7 7M3 12h17" /></template>
    <template v-else-if="name === 'left'"><path d="m15 5-7 7 7 7" /></template>
    <template v-else-if="name === 'right'"><path d="m9 5 7 7-7 7" /></template>
    <template v-else-if="name === 'bookmark'"><path d="M6 20V5a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v15l-6-4-6 4Z" /></template>
    <template v-else-if="name === 'markAdd'"><path d="M6 20V5a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v15l-6-4-6 4ZM12 7v6M9 10h6" /></template>
    <template v-else-if="name === 'contents'"><path d="M9 6h11M9 12h11M9 18h11M4 6h.2M4 12h.2M4 18h.2" /></template>
    <template v-else-if="name === 'font'"><path d="m3 18 5.25-12h.5L14 18M5 14h7M20 13v5M20 14c-1.8-2.3-5-.8-5 1.6s2.9 3.4 5 1.4" /></template>
    <template v-else-if="name === 'keyboard'">
      <rect x="3" y="5.5" width="18" height="13" rx="2.7" />
      <path d="M6.5 10h.15m3.55 0h.15m3.55 0h.15m3.55 0h.15m-11.25 4h.15m3.35 0h4m3.35 0h.15" />
    </template>
    <template v-else-if="name === 'grid'"><rect x="4" y="4" width="6" height="6" rx="1" /><rect x="14" y="4" width="6" height="6" rx="1" /><rect x="4" y="14" width="6" height="6" rx="1" /><rect x="14" y="14" width="6" height="6" rx="1" /></template>
    <template v-else-if="name === 'list'"><path d="M9 6h11M9 12h11M9 18h11M4 6h.2M4 12h.2M4 18h.2" /></template>
    <template v-else-if="name === 'more'"><circle cx="5" cy="12" r="1" /><circle cx="12" cy="12" r="1" /><circle cx="19" cy="12" r="1" /></template>
    <template v-else-if="name === 'close'"><path d="m6 6 12 12M18 6 6 18" /></template>
    <template v-else-if="name === 'trash'"><path d="M4 6h16m-11 0V4h6v2M6 6l1 14h10l1-14M10 10v6m4-6v6" /></template>
    <template v-else-if="name === 'check'"><path d="m5 12 4 4L19 6" /></template>
    <template v-else-if="name === 'minus'"><path d="M5 12h14" /></template>
    <template v-else-if="name === 'clock'"><circle cx="12" cy="12" r="8.5" /><path d="M12 7.5v5l3 2" /></template>
    <template v-else-if="name === 'alert'"><circle cx="12" cy="12" r="8.5" /><path d="M12 8v4.5M12 16h.01" /></template>
  </svg>
</template>
