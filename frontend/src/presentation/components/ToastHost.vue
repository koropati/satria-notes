<script setup lang="ts">
import { X } from '@lucide/vue'

import { useUiStore } from '@/application/stores/ui'

const ui = useUiStore()
</script>

<template>
  <div
    class="pointer-events-none fixed inset-x-0 bottom-20 z-50 flex flex-col items-center gap-2 px-4 md:bottom-6 md:left-auto md:items-end"
    aria-live="polite"
  >
    <div
      v-for="t in ui.toasts"
      :key="t.id"
      class="pointer-events-auto flex max-w-sm animate-in items-center gap-3 rounded-xl px-4 py-3 text-sm shadow-lg"
      :class="t.tone === 'error' ? 'bg-red-600 text-white' : 'bg-stone-900 text-stone-50 dark:bg-stone-100 dark:text-stone-900'"
      role="status"
    >
      <span class="flex-1">{{ t.message }}</span>
      <button
        v-if="t.action"
        class="font-semibold text-accent-400 hover:underline dark:text-accent-700"
        @click="t.action.run(); ui.dismiss(t.id)"
      >
        {{ t.action.label }}
      </button>
      <button class="opacity-70 hover:opacity-100" aria-label="Tutup" @click="ui.dismiss(t.id)">
        <X class="size-4" />
      </button>
    </div>
  </div>
</template>
