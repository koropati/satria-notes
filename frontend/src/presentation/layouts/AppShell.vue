<script setup lang="ts">
import {
  Archive,
  LayoutGrid,
  LogOut,
  Menu,
  Monitor,
  Moon,
  Pencil,
  Plus,
  Rows3,
  Search,
  Settings,
  StickyNote,
  Sun,
  Tag,
  Trash2,
  Users,
} from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'
import { RouterLink, RouterView, useRoute, useRouter } from 'vue-router'

import { useEntriesStore } from '@/application/stores/entries'
import { useLabelsStore } from '@/application/stores/labels'
import { useSessionStore } from '@/application/stores/session'
import { useUiStore, type Theme } from '@/application/stores/ui'
import { useRealtimeSync } from '@/application/sync'
import CommandPalette from '../components/CommandPalette.vue'
import LabelManager from '../components/LabelManager.vue'
import NoteEditor from '../components/NoteEditor.vue'
import SyncBadge from '../components/SyncBadge.vue'
import UserAvatar from '../components/UserAvatar.vue'
import { useClickOutside, useShortcuts } from '../composables/dom'

const session = useSessionStore()
const labels = useLabelsStore()
const entries = useEntriesStore()
const ui = useUiStore()
const route = useRoute()
const router = useRouter()
const collapsed = ref(false)
const menuOpen = ref(false)
const menu = ref<HTMLElement | null>(null)
useClickOutside(menu, () => (menuOpen.value = false))

useRealtimeSync()
onMounted(() => labels.load().catch(() => undefined))

const editing = computed(() => (typeof route.query.note === 'string' ? route.query.note : null))
const isMac = /Mac|iPhone|iPad/.test(navigator.platform)
const themes: Array<{ value: Theme; label: string; icon: typeof Sun }> = [
  { value: 'system', label: 'Ikuti sistem', icon: Monitor },
  { value: 'light', label: 'Terang', icon: Sun },
  { value: 'dark', label: 'Gelap', icon: Moon },
]

function closeEditor() {
  const { note: _omit, ...rest } = route.query
  void router.replace({ query: rest })
}

function compose() {
  if (route.name !== 'notes') void router.push({ name: 'notes' })
  ui.composeRequest++
}

async function logout() {
  await session.logout()
  entries.clear()
  await router.replace({ name: 'login' })
}

useShortcuts({
  'mod+k': () => (ui.paletteOpen = !ui.paletteOpen),
  n: compose,
  '/': () => (ui.paletteOpen = true),
})

const nav = [
  { to: { name: 'notes' }, label: 'Catatan', icon: StickyNote },
  { to: { name: 'archive' }, label: 'Arsip', icon: Archive },
  { to: { name: 'trash' }, label: 'Sampah', icon: Trash2 },
]
const linkClass =
  'flex items-center gap-4 rounded-r-full py-2.5 pr-3 pl-6 text-sm font-medium text-stone-700 transition-colors hover:bg-stone-200/70 dark:text-stone-300 dark:hover:bg-stone-800'
const activeClass = '!bg-accent-100 !text-stone-900 dark:!bg-accent-700/30 dark:!text-accent-100'
</script>

<template>
  <div class="flex min-h-dvh">
    <aside
      class="sticky top-0 hidden h-dvh shrink-0 flex-col overflow-y-auto pt-3 pb-6 transition-[width] md:flex"
      :class="collapsed ? 'w-[72px]' : 'w-64'"
      aria-label="Navigasi"
    >
      <div class="mb-3 flex h-12 items-center gap-3 px-4">
        <button class="icon-btn" aria-label="Ciutkan menu" @click="collapsed = !collapsed"><Menu class="size-5" /></button>
        <span v-if="!collapsed" class="flex items-center gap-2 font-semibold tracking-tight">
          <img src="/icon.svg" alt="" class="size-7" /> Notes
        </span>
      </div>
      <nav class="space-y-0.5 pr-3">
        <RouterLink v-for="n in nav.slice(0, 1)" :key="n.label" :to="n.to" :class="linkClass" :active-class="activeClass" exact-active-class="" :title="n.label">
          <component :is="n.icon" class="size-5 shrink-0" /><span v-if="!collapsed">{{ n.label }}</span>
        </RouterLink>
        <RouterLink
          v-for="l in labels.sorted"
          :key="l.id"
          :to="{ name: 'label', params: { label: l.id } }"
          :class="linkClass"
          :active-class="activeClass"
          :title="l.name"
        >
          <Tag class="size-5 shrink-0" /><span v-if="!collapsed" class="truncate">{{ l.name }}</span>
        </RouterLink>
        <button :class="[linkClass, 'w-full']" title="Kelola label" @click="ui.labelManagerOpen = true">
          <Pencil class="size-5 shrink-0" /><span v-if="!collapsed">Kelola label</span>
        </button>
        <RouterLink v-for="n in nav.slice(1)" :key="n.label" :to="n.to" :class="linkClass" :active-class="activeClass" :title="n.label">
          <component :is="n.icon" class="size-5 shrink-0" /><span v-if="!collapsed">{{ n.label }}</span>
        </RouterLink>
        <RouterLink v-if="session.isAdmin" :to="{ name: 'admin' }" :class="linkClass" :active-class="activeClass" title="Kelola pengguna">
          <Users class="size-5 shrink-0" /><span v-if="!collapsed">Kelola pengguna</span>
        </RouterLink>
      </nav>
    </aside>

    <div class="flex min-w-0 flex-1 flex-col">
      <header class="sticky top-0 z-20 flex h-16 items-center gap-2 border-b border-stone-200/80 bg-stone-50/85 px-3 backdrop-blur md:px-4 dark:border-stone-800/80 dark:bg-stone-950/85">
        <img src="/icon.svg" alt="" class="size-8 md:hidden" />
        <button
          class="flex h-11 min-w-0 flex-1 items-center gap-3 rounded-xl bg-stone-200/60 px-4 text-left text-sm text-stone-500 transition-colors hover:bg-stone-200 md:max-w-2xl dark:bg-stone-800/70 dark:hover:bg-stone-800"
          @click="ui.paletteOpen = true"
        >
          <Search class="size-5 shrink-0" />
          <span class="flex-1 truncate">Cari catatan</span>
          <kbd class="hidden rounded border border-stone-300 px-1.5 text-xs sm:inline dark:border-stone-700">{{ isMac ? '⌘' : 'Ctrl' }} K</kbd>
        </button>
        <div class="ml-auto flex items-center gap-1">
          <SyncBadge />
          <button
            class="icon-btn hidden sm:inline-flex"
            :aria-label="ui.layout === 'grid' ? 'Tampilan daftar' : 'Tampilan grid'"
            :title="ui.layout === 'grid' ? 'Tampilan daftar' : 'Tampilan grid'"
            @click="ui.layout = ui.layout === 'grid' ? 'list' : 'grid'"
          >
            <Rows3 v-if="ui.layout === 'grid'" class="size-5" />
            <LayoutGrid v-else class="size-5" />
          </button>
          <div ref="menu" class="relative">
            <button
              class="rounded-full"
              :aria-label="`Akun ${session.user?.name ?? ''}`"
              aria-haspopup="menu"
              :aria-expanded="menuOpen"
              @click="menuOpen = !menuOpen"
            >
              <UserAvatar />
            </button>
            <div v-if="menuOpen" class="popover top-11 right-0 w-64" role="menu">
              <div class="flex items-center gap-3 px-2 py-2">
                <UserAvatar size="size-10 text-base" />
                <div class="min-w-0">
                  <p class="truncate text-sm font-medium">{{ session.user?.name }}</p>
                  <p class="truncate text-xs text-stone-500">{{ session.user?.email }}</p>
                </div>
              </div>
              <RouterLink :to="{ name: 'settings' }" class="btn-ghost w-full justify-start" role="menuitem" @click="menuOpen = false">
                <Settings class="size-4" /> Profil &amp; keamanan
              </RouterLink>
              <RouterLink v-if="session.isAdmin" :to="{ name: 'admin' }" class="btn-ghost w-full justify-start" role="menuitem" @click="menuOpen = false">
                <Users class="size-4" /> Kelola pengguna
              </RouterLink>
              <p class="px-2 pt-2 pb-1 text-xs font-medium text-stone-500">Tema</p>
              <div class="grid grid-cols-3 gap-1 px-1">
                <button
                  v-for="t in themes"
                  :key="t.value"
                  class="flex flex-col items-center gap-1 rounded-lg py-2 text-xs"
                  :class="ui.theme === t.value ? 'bg-stone-100 font-medium dark:bg-stone-800' : 'text-stone-500 hover:bg-stone-100 dark:hover:bg-stone-800'"
                  role="menuitemradio"
                  :aria-checked="ui.theme === t.value"
                  @click="ui.theme = t.value"
                >
                  <component :is="t.icon" class="size-4" />{{ t.label }}
                </button>
              </div>
              <button class="btn-ghost mt-2 w-full justify-start" role="menuitem" @click="logout"><LogOut class="size-4" /> Keluar</button>
            </div>
          </div>
        </div>
      </header>

      <main class="flex-1 px-3 pt-6 pb-28 md:px-6 md:pb-10">
        <RouterView />
      </main>
    </div>

    <nav
      class="fixed inset-x-0 bottom-0 z-20 grid grid-cols-5 border-t border-stone-200 bg-stone-50/95 pb-[env(safe-area-inset-bottom)] backdrop-blur md:hidden dark:border-stone-800 dark:bg-stone-950/95"
      aria-label="Navigasi utama"
    >
      <RouterLink :to="{ name: 'notes' }" class="flex flex-col items-center gap-0.5 py-2 text-[11px] text-stone-500" exact-active-class="!text-stone-900 dark:!text-white">
        <StickyNote class="size-5" />Catatan
      </RouterLink>
      <button class="flex flex-col items-center gap-0.5 py-2 text-[11px] text-stone-500" @click="ui.paletteOpen = true"><Search class="size-5" />Cari</button>
      <button class="-mt-5 mx-auto grid size-14 place-items-center rounded-2xl bg-accent-500 text-white shadow-lg" aria-label="Catatan baru" @click="compose">
        <Plus class="size-7" />
      </button>
      <button class="flex flex-col items-center gap-0.5 py-2 text-[11px] text-stone-500" @click="ui.labelManagerOpen = true"><Tag class="size-5" />Label</button>
      <RouterLink :to="{ name: 'archive' }" class="flex flex-col items-center gap-0.5 py-2 text-[11px] text-stone-500" active-class="!text-stone-900 dark:!text-white">
        <Archive class="size-5" />Arsip
      </RouterLink>
    </nav>

    <CommandPalette />
    <LabelManager />
    <NoteEditor :id="editing" @close="closeEditor" />
  </div>
</template>
