<script setup lang="ts">
import { AlarmClock, X } from '@lucide/vue'
import { computed } from 'vue'

import { formatReminder, isPast } from '@/domain/reminders'

const props = defineProps<{ at: string; removable?: boolean }>()
defineEmits<{ remove: [] }>()
const past = computed(() => isPast(props.at))
</script>

<template>
  <span
    class="group/chip inline-flex items-center gap-1 rounded-full bg-stone-900/8 py-0.5 pr-1 pl-2 text-xs dark:bg-white/10"
    :title="past ? 'Pengingat sudah lewat' : 'Pengingat'"
  >
    <AlarmClock class="size-3.5" />
    <span :class="{ 'line-through opacity-70': past }">{{ formatReminder(at) }}</span>
    <button
      v-if="removable"
      type="button"
      class="grid size-4 place-items-center rounded-full opacity-60 hover:bg-stone-900/10 hover:opacity-100 dark:hover:bg-white/15"
      aria-label="Hapus pengingat"
      @click.stop="$emit('remove')"
    >
      <X class="size-3" />
    </button>
  </span>
</template>
