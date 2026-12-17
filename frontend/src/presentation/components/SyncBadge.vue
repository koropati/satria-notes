<script setup lang="ts">
import { Check, CloudOff, LoaderCircle, TriangleAlert } from '@lucide/vue'
import { computed } from 'vue'

import { useUiStore } from '@/application/stores/ui'

const ui = useUiStore()
const state = computed(() => {
  if (ui.connection === 'offline') return { icon: CloudOff, text: 'Offline', cls: 'text-amber-600' }
  if (ui.save === 'saving') return { icon: LoaderCircle, text: 'Menyimpan…', cls: 'text-stone-500', spin: true }
  if (ui.save === 'error') return { icon: TriangleAlert, text: 'Gagal menyimpan', cls: 'text-red-600' }
  if (ui.save === 'saved') return { icon: Check, text: 'Tersimpan', cls: 'text-stone-500' }
  return null
})
</script>

<template>
  <span v-if="state" class="hidden items-center gap-1.5 text-xs sm:inline-flex" :class="state.cls" role="status">
    <component :is="state.icon" class="size-4" :class="{ 'animate-spin': state.spin }" />
    {{ state.text }}
  </span>
</template>
