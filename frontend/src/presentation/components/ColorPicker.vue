<script setup lang="ts">
import { Check, Palette } from '@lucide/vue'
import { ref } from 'vue'

import { NOTE_COLORS, type NoteColor } from '@/domain/types'
import { useClickOutside } from '../composables/dom'
import { NOTE_COLOR_CLASS, NOTE_COLOR_NAME } from '../noteColors'

defineProps<{ modelValue: NoteColor | null }>()
const emit = defineEmits<{ 'update:modelValue': [NoteColor | null] }>()
const open = ref(false)
const root = ref<HTMLElement | null>(null)
useClickOutside(root, () => (open.value = false))
const options: Array<NoteColor | 'none'> = ['none', ...NOTE_COLORS]

function pick(c: NoteColor | 'none') {
  emit('update:modelValue', c === 'none' ? null : c)
  open.value = false
}
</script>

<template>
  <div ref="root" class="relative" @click.stop>
    <button type="button" class="icon-btn" title="Warna latar" aria-label="Warna latar" @click="open = !open">
      <Palette class="size-[18px]" />
    </button>
    <div v-if="open" class="popover bottom-11 left-0 grid w-max grid-cols-6 gap-1.5" role="listbox" aria-label="Warna">
      <button
        v-for="c in options"
        :key="c"
        type="button"
        class="grid size-8 place-items-center rounded-full border-2 transition-transform hover:scale-110"
        :class="NOTE_COLOR_CLASS[c]"
        :title="NOTE_COLOR_NAME[c]"
        :aria-label="NOTE_COLOR_NAME[c]"
        :aria-selected="(modelValue ?? 'none') === c"
        role="option"
        @click="pick(c)"
      >
        <Check v-if="(modelValue ?? 'none') === c" class="size-4" />
      </button>
    </div>
  </div>
</template>
