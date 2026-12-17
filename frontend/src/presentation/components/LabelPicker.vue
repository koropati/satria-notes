<script setup lang="ts">
import { Plus, Tag } from '@lucide/vue'
import { computed, ref } from 'vue'

import { useLabelsStore } from '@/application/stores/labels'
import { useUiStore } from '@/application/stores/ui'
import { useClickOutside } from '../composables/dom'

const props = defineProps<{ modelValue: string[] }>()
const emit = defineEmits<{ 'update:modelValue': [string[]] }>()
const labels = useLabelsStore()
const ui = useUiStore()
const open = ref(false)
const query = ref('')
const root = ref<HTMLElement | null>(null)
useClickOutside(root, () => (open.value = false))

const shown = computed(() => {
  const q = query.value.trim().toLowerCase()
  return labels.sorted.filter((l) => !q || l.name.toLowerCase().includes(q))
})
const canCreate = computed(
  () => query.value.trim() && !labels.items.some((l) => l.name.toLowerCase() === query.value.trim().toLowerCase()),
)

function toggle(id: string) {
  const set = new Set(props.modelValue)
  if (set.has(id)) set.delete(id)
  else set.add(id)
  emit('update:modelValue', [...set])
}

async function create() {
  try {
    const l = await labels.create(query.value.trim())
    query.value = ''
    emit('update:modelValue', [...props.modelValue, l.id])
  } catch (e) {
    ui.toast(e instanceof Error ? e.message : 'Gagal membuat label', 'error')
  }
}
</script>

<template>
  <div ref="root" class="relative" @click.stop>
    <button type="button" class="icon-btn" title="Label" aria-label="Label" @click="open = !open">
      <Tag class="size-[18px]" />
    </button>
    <div v-if="open" class="popover bottom-11 left-0 w-60">
      <input v-model="query" class="field mb-1" placeholder="Cari atau buat label" maxlength="50" @keydown.enter.prevent="canCreate && create()" />
      <ul class="max-h-56 overflow-y-auto">
        <li v-for="l in shown" :key="l.id">
          <label class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-stone-100 dark:hover:bg-stone-800">
            <input type="checkbox" class="accent-accent-600" :checked="modelValue.includes(l.id)" @change="toggle(l.id)" />
            <span class="truncate">{{ l.name }}</span>
          </label>
        </li>
      </ul>
      <button v-if="canCreate" type="button" class="btn-ghost w-full justify-start" @click="create">
        <Plus class="size-4" /> Buat “{{ query.trim() }}”
      </button>
    </div>
  </div>
</template>
