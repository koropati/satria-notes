<script setup lang="ts">
import {
  Archive,
  Bell,
  LayoutGrid,
  LogOut,
  Menu,
  Monitor,
  Moon,
  Plus,
  Rows3,
  Search,
  Settings,
  StickyNote,
  Sun,
  Users,
} from '@lucide/vue'
import { computed, onMounted, ref, watch } from 'vue'
import { RouterLink, RouterView, useRoute, useRouter } from 'vue-router'

import { useEntriesStore } from '@/application/stores/entries'
import { useLabelsStore } from '@/application/stores/labels'
import { useNotificationsStore } from '@/application/stores/notifications'
import { useSessionStore } from '@/application/stores/session'
import { useUiStore, type Theme } from '@/application/stores/ui'
import { useRealtimeSync } from '@/application/sync'
import CommandPalette from '../components/CommandPalette.vue'
import LabelManager from '../components/LabelManager.vue'
import NoteEditor from '../components/NoteEditor.vue'
import SideNav from '../components/SideNav.vue'
import SyncBadge from '../components/SyncBadge.vue'
import UserAvatar from '../components/UserAvatar.vue'
import { useClickOutside, useShortcuts } from '../composables/dom'

const session = useSessionStore()
const labels = useLabelsStore()
const entries = useEntriesStore()
const ui = useUiStore()
const route = useRoute()
const router = useRouter()
const notifications = useNotificationsStore()
const menuOpen = ref(false)
const menu = ref<HTMLElement | null>(null)
useClickOutside(menu, () => (menuOpen.value = false))

useRealtimeSync()
onMounted(() => {
  labels.load().catch(() => undefined)
  void notifications.refresh()
})

// Desktop: the hamburger pins the menu wide or narrow; a narrow menu widens while hovered
// (over the content, which does not move). Phones: the hamburger opens a drawer.
const desktop = window.matchMedia('(min-width: 768px)')
const drawerOpen = ref(false)
const hovering = ref(false)
let hoverTimer: ReturnType<typeof setTimeout> | undefined
const wide = computed(() => !ui.navCollapsed || hovering.value)

function toggleNav() {
  if (desktop.matches) {
    ui.navCollapsed = !ui.navCollapsed
    hovering.value = false
  } else drawerOpen.value = !drawerOpen.value
}

function hover(on: boolean) {
  clearTimeout(hoverTimer)
  if (!ui.navCollapsed) return
  hoverTimer = setTimeout(() => (hovering.value = on), on ? 150 : 0)
}

watch(() => route.fullPath, () => (drawerOpen.value = false))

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

</script>

<template>
  <div class="min-h-dvh">
    <header
      class="sticky top-0 z-30 flex h-16 items-center gap-1 border-b border-stone-200 bg-stone-50/90 px-2 backdrop-blur md:px-3 dark:border-stone-800 dark:bg-stone-950/90"
    >
      <button
        class="icon-btn size-12"
        aria-label="Menu utama"
        title="Menu utama"
        :aria-expanded="desktop.matches ? wide : drawerOpen"
        @click="toggleNav"
      >
        <Menu class="size-6" />
      </button>
      <RouterLink :to="{ name: 'notes' }" class="mr-2 flex shrink-0 items-center gap-2 pr-2 md:mr-6">
        <img src="/icon.svg" alt="" class="size-9" />
        <span class="hidden text-xl font-medium tracking-tight sm:inline">Notes</span>
      </RouterLink>
      <button
        class="flex h-11 min-w-0 flex-1 items-center gap-3 rounded-xl bg-stone-200/60 px-4 text-left text-sm text-stone-500 transition-colors hover:bg-stone-200 md:max-w-3xl dark:bg-stone-800/70 dark:hover:bg-stone-800"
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

    <div class="flex">
      <!-- Keeps the content beside the pinned menu width; a hover-widened menu overlays it. -->
      <div class="hidden shrink-0 transition-[width] duration-200 md:block" :class="ui.navCollapsed ? 'w-20' : 'w-72'">
        <nav
          class="fixed top-16 bottom-0 left-0 z-20 overflow-x-hidden overflow-y-auto bg-stone-50 transition-[width,box-shadow] duration-200 dark:bg-stone-950"
          :class="[wide ? 'w-72' : 'w-20', ui.navCollapsed && hovering ? 'shadow-[4px_0_16px_-8px_rgb(0_0_0/0.35)]' : '']"
          aria-label="Navigasi"
          @mouseenter="hover(true)"
          @mouseleave="hover(false)"
          @focusin="hover(true)"
          @focusout="hover(false)"
        >
          <SideNav :wide="wide" />
        </nav>
      </div>

      <main class="min-w-0 flex-1 px-3 pt-6 pb-28 md:px-6 md:pb-10">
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
      <RouterLink :to="{ name: 'reminders' }" class="flex flex-col items-center gap-0.5 py-2 text-[11px] text-stone-500" active-class="!text-stone-900 dark:!text-white">
        <Bell class="size-5" />Pengingat
      </RouterLink>
      <RouterLink :to="{ name: 'archive' }" class="flex flex-col items-center gap-0.5 py-2 text-[11px] text-stone-500" active-class="!text-stone-900 dark:!text-white">
        <Archive class="size-5" />Arsip
      </RouterLink>
    </nav>

    <!-- Phone drawer -->
    <Transition enter-from-class="opacity-0" leave-to-class="opacity-0" enter-active-class="transition-opacity" leave-active-class="transition-opacity">
      <div v-if="drawerOpen" class="fixed inset-0 z-40 bg-black/40 md:hidden" aria-hidden="true" @click="drawerOpen = false" />
    </Transition>
    <Transition enter-from-class="-translate-x-full" leave-to-class="-translate-x-full" enter-active-class="transition-transform" leave-active-class="transition-transform">
      <nav
        v-if="drawerOpen"
        class="fixed inset-y-0 left-0 z-50 w-72 overflow-y-auto bg-stone-50 pt-[env(safe-area-inset-top)] shadow-2xl md:hidden dark:bg-stone-950"
        aria-label="Navigasi"
      >
        <div class="flex h-16 items-center gap-2 border-b border-stone-200 px-5 dark:border-stone-800">
          <img src="/icon.svg" alt="" class="size-9" /><span class="text-xl font-medium tracking-tight">Notes</span>
        </div>
        <SideNav wide @navigate="drawerOpen = false" />
      </nav>
    </Transition>

    <CommandPalette />
    <LabelManager />
    <NoteEditor :id="editing" @close="closeEditor" />
  </div>
</template>
