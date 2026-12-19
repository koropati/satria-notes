<script setup lang="ts">
// Keep-style navigation. Icons keep the same position whether the menu is wide (pill items)
// or narrow (round items), so expanding/collapsing never makes them jump.
import { Archive, Bell, Lightbulb, Pencil, Tag, Trash2, Users } from '@lucide/vue'
import { computed } from 'vue'
import { RouterLink, useRoute } from 'vue-router'

import { useLabelsStore } from '@/application/stores/labels'
import { useSessionStore } from '@/application/stores/session'
import { useUiStore } from '@/application/stores/ui'

defineProps<{ wide: boolean }>()
const emit = defineEmits<{ navigate: [] }>()
const labels = useLabelsStore()
const session = useSessionStore()
const ui = useUiStore()
const route = useRoute()

const items = computed(() => [
  { key: 'notes', to: { name: 'notes' }, label: 'Catatan', icon: Lightbulb },
  { key: 'reminders', to: { name: 'reminders' }, label: 'Pengingat', icon: Bell },
  ...labels.sorted.map((l) => ({ key: `label:${l.id}`, to: { name: 'label', params: { label: l.id } }, label: l.name, icon: Tag })),
  { key: 'edit-labels', label: 'Edit label', icon: Pencil },
  { key: 'archive', to: { name: 'archive' }, label: 'Arsip', icon: Archive },
  { key: 'trash', to: { name: 'trash' }, label: 'Sampah', icon: Trash2 },
  ...(session.isAdmin ? [{ key: 'admin', to: { name: 'admin' }, label: 'Kelola pengguna', icon: Users }] : []),
])

const current = computed(() =>
  route.name === 'label' ? `label:${String(route.params.label)}` : String(route.name ?? ''),
)

function editLabels() {
  ui.labelManagerOpen = true
  emit('navigate')
}
</script>

<template>
  <ul class="space-y-0.5 py-2">
    <li v-for="item in items" :key="item.key">
      <component
        :is="item.to ? RouterLink : 'button'"
        v-bind="item.to ? { to: item.to } : { type: 'button' }"
        class="flex h-12 items-center gap-5 overflow-hidden text-sm font-medium whitespace-nowrap transition-[width,margin,padding,border-radius,background-color] duration-200"
        :class="[
          wide ? 'ml-0 w-[calc(100%-0.5rem)] rounded-r-full pl-6' : 'ml-4 w-12 rounded-full pl-3',
          current === item.key
            ? 'bg-accent-100 text-stone-900 dark:bg-accent-700/35 dark:text-accent-100'
            : 'text-stone-700 hover:bg-stone-200/70 dark:text-stone-300 dark:hover:bg-stone-800',
        ]"
        :title="wide ? undefined : item.label"
        :aria-label="item.label"
        :aria-current="current === item.key ? 'page' : undefined"
        @click="item.to ? emit('navigate') : editLabels()"
      >
        <component :is="item.icon" class="size-6 shrink-0 stroke-[1.75]" />
        <span class="truncate pr-3 transition-opacity duration-200" :class="wide ? 'opacity-100' : 'opacity-0'">{{ item.label }}</span>
      </component>
    </li>
  </ul>
</template>
