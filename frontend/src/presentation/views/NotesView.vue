<script setup lang="ts">
import { Archive, Lightbulb, Tag, Trash2 } from '@lucide/vue'
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useRouter } from 'vue-router'

import { useEntriesStore } from '@/application/stores/entries'
import { useLabelsStore } from '@/application/stores/labels'
import { useUiStore } from '@/application/stores/ui'
import type { EntryView, FeedFilter } from '@/domain/types'
import NoteCard from '../components/NoteCard.vue'
import NoteComposer from '../components/NoteComposer.vue'

const props = defineProps<{ view: EntryView; label?: string }>()
const store = useEntriesStore()
const labels = useLabelsStore()
const ui = useUiStore()
const router = useRouter()
const sentinel = ref<HTMLElement | null>(null)
const confirmEmpty = ref(false)

// Notes module shows notes; archive and trash hold every kind of entry.
const filter = computed<FeedFilter>(() => ({
  view: props.view,
  kind: props.view === 'active' ? 'note' : undefined,
  label: props.label,
}))
const state = computed(() => store.feedState(filter.value))
const all = computed(() => store.feed(filter.value))
const pinned = computed(() => (props.view === 'active' ? all.value.filter((e) => e.pinned) : []))
const others = computed(() => (props.view === 'active' ? all.value.filter((e) => !e.pinned) : all.value))
const labelName = computed(() => (props.label ? labels.byId.get(props.label)?.name : undefined))

const columns = computed(() =>
  ui.layout === 'grid' ? 'columns-1 gap-4 sm:columns-2 lg:columns-3 2xl:columns-4' : 'mx-auto max-w-2xl',
)

async function more() {
  try {
    await store.loadMore(filter.value)
  } catch (e) {
    ui.toast(e instanceof Error ? e.message : 'Gagal memuat', 'error')
  }
}

watch(filter, () => !state.value.loaded && void more(), { immediate: true })

const observer = new IntersectionObserver((entries) => {
  if (entries.some((e) => e.isIntersecting) && state.value.loaded && !state.value.done) void more()
}, { rootMargin: '600px' })
watch(sentinel, (el, old) => {
  if (old) observer.unobserve(old)
  if (el) observer.observe(el)
})
onBeforeUnmount(() => observer.disconnect())

function open(id: string) {
  void router.push({ query: { note: id } })
}

async function emptyTrash() {
  if (!confirmEmpty.value) {
    confirmEmpty.value = true
    setTimeout(() => (confirmEmpty.value = false), 3000)
    return
  }
  try {
    await store.emptyTrash()
    ui.toast('Sampah dikosongkan')
  } catch (e) {
    ui.toast(e instanceof Error ? e.message : 'Gagal', 'error')
  }
}

const empty = computed(() => {
  if (props.view === 'trash') return { icon: Trash2, text: 'Sampah kosong' }
  if (props.view === 'archived') return { icon: Archive, text: 'Catatan yang diarsipkan muncul di sini' }
  if (props.label) return { icon: Tag, text: 'Belum ada catatan dengan label ini' }
  return { icon: Lightbulb, text: 'Catatan yang kamu tambahkan muncul di sini' }
})
</script>

<template>
  <div>
    <h1 v-if="labelName" class="mx-auto mb-4 max-w-xl text-xl font-semibold tracking-tight">{{ labelName }}</h1>
    <NoteComposer v-if="view === 'active'" :label="label" />
    <div v-if="view === 'trash'" class="mx-auto mb-6 flex max-w-2xl flex-wrap items-center justify-center gap-3 text-sm text-stone-500 italic">
      Catatan di sampah bisa dipulihkan atau dihapus permanen.
      <button v-if="all.length" class="btn not-italic" :class="confirmEmpty ? 'bg-red-600 text-white' : 'text-accent-700 hover:bg-accent-50 dark:text-accent-400 dark:hover:bg-white/5'" @click="emptyTrash">
        {{ confirmEmpty ? 'Yakin? Klik lagi' : 'Kosongkan sampah' }}
      </button>
    </div>

    <div v-if="!state.loaded && state.loading" :class="columns" aria-busy="true" aria-label="Memuat">
      <div v-for="i in 8" :key="i" class="mb-4 animate-pulse break-inside-avoid rounded-xl border border-stone-200 bg-white p-4 dark:border-stone-800 dark:bg-stone-900">
        <div class="h-4 w-2/3 rounded bg-stone-200 dark:bg-stone-800" />
        <div class="mt-3 space-y-2">
          <div v-for="j in (i % 3) + 2" :key="j" class="h-3 rounded bg-stone-100 dark:bg-stone-800/70" />
        </div>
      </div>
    </div>

    <template v-else>
      <section v-if="pinned.length" class="mb-8">
        <h2 class="mb-2 px-1 text-xs font-medium tracking-wide text-stone-500 uppercase" :class="ui.layout === 'list' ? 'mx-auto max-w-2xl' : ''">Disematkan</h2>
        <div :class="columns">
          <NoteCard v-for="e in pinned" :key="e.id" :entry="e" :layout="ui.layout" @open="open" />
        </div>
      </section>
      <section v-if="others.length">
        <h2 v-if="pinned.length" class="mb-2 px-1 text-xs font-medium tracking-wide text-stone-500 uppercase" :class="ui.layout === 'list' ? 'mx-auto max-w-2xl' : ''">Lainnya</h2>
        <div :class="columns">
          <NoteCard v-for="e in others" :key="e.id" :entry="e" :layout="ui.layout" @open="open" />
        </div>
      </section>
      <div v-if="state.loaded && !all.length" class="flex flex-col items-center gap-4 py-24 text-stone-400">
        <component :is="empty.icon" class="size-24 stroke-1" />
        <p class="text-lg">{{ empty.text }}</p>
      </div>
      <div ref="sentinel" class="h-px" />
      <p v-if="state.loading && state.loaded" class="py-6 text-center text-sm text-stone-500">Memuat…</p>
    </template>
  </div>
</template>
