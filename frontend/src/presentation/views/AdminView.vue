<script setup lang="ts">
// Account administration. Admins see account metadata only; notes stay end-to-end encrypted.
import { Check, Copy, KeyRound, Search, ShieldCheck, ShieldOff, Trash2, UserCheck, UserPlus, UserX, X } from '@lucide/vue'
import { onMounted, ref, watch } from 'vue'

import { useAdminStore } from '@/application/stores/admin'
import { useSessionStore } from '@/application/stores/session'
import { useUiStore } from '@/application/stores/ui'
import type { ManagedUser, Role } from '@/domain/types'

const admin = useAdminStore()
const session = useSessionStore()
const ui = useUiStore()
const message = (e: unknown) => (e instanceof Error ? e.message : 'Gagal')

onMounted(() => {
  void admin.load().catch((e) => ui.toast(message(e), 'error'))
  void admin.loadMetrics().catch(() => undefined)
})

let debounce: ReturnType<typeof setTimeout> | undefined
watch(
  () => [admin.query.q, admin.query.role, admin.query.status],
  () => {
    clearTimeout(debounce)
    debounce = setTimeout(() => void admin.load().catch((e) => ui.toast(message(e), 'error')), 250)
  },
)

const busy = ref<string | null>(null)
/** Row whose delete button was pressed once; a second press confirms. */
const confirmDelete = ref<string | null>(null)

async function act(u: ManagedUser, run: () => Promise<unknown>, done: string) {
  busy.value = u.id
  try {
    await run()
    ui.toast(done)
  } catch (e) {
    ui.toast(message(e), 'error')
  } finally {
    busy.value = null
  }
}

const toggleRole = (u: ManagedUser) =>
  act(
    u,
    () => admin.update(u.id, { role: u.role === 'admin' ? 'user' : 'admin' }),
    u.role === 'admin' ? `${u.name} sekarang pengguna biasa.` : `${u.name} sekarang admin.`,
  )
const toggleStatus = (u: ManagedUser) =>
  act(
    u,
    () => admin.update(u.id, { status: u.status === 'active' ? 'suspended' : 'active' }),
    u.status === 'active' ? `${u.name} ditangguhkan dan dikeluarkan.` : `${u.name} diaktifkan lagi.`,
  )
const sendReset = (u: ManagedUser) =>
  act(u, () => admin.sendReset(u.id), `Tautan atur kata sandi dikirim ke ${u.email}.`)

function remove(u: ManagedUser) {
  if (confirmDelete.value !== u.id) {
    confirmDelete.value = u.id
    setTimeout(() => confirmDelete.value === u.id && (confirmDelete.value = null), 4000)
    return
  }
  confirmDelete.value = null
  void act(u, () => admin.remove(u.id), `Akun ${u.email} dan semua isinya dihapus.`)
}

// --- Invite --------------------------------------------------------------------------------
const dialog = ref<HTMLDialogElement | null>(null)
const inv = ref({ name: '', email: '', role: 'user' as Role })
const invBusy = ref(false)
const invError = ref('')
const invLink = ref('')
const copied = ref(false)

function openInvite() {
  inv.value = { name: '', email: '', role: 'user' }
  invError.value = invLink.value = ''
  dialog.value?.showModal()
}

async function invite() {
  invBusy.value = true
  invError.value = ''
  try {
    invLink.value = await admin.invite(inv.value.name.trim(), inv.value.email.trim(), inv.value.role)
  } catch (e) {
    invError.value = message(e)
  } finally {
    invBusy.value = false
  }
}

async function copyLink() {
  try {
    await navigator.clipboard.writeText(invLink.value)
    copied.value = true
    setTimeout(() => (copied.value = false), 2000)
  } catch {
    ui.toast('Tidak bisa menyalin. Salin manual dari kotak di atas.', 'error')
  }
}

// --- Formatting ----------------------------------------------------------------------------
const date = new Intl.DateTimeFormat('id-ID', { dateStyle: 'medium' })
const dateTime = new Intl.DateTimeFormat('id-ID', { dateStyle: 'medium', timeStyle: 'short' })
function bytes(n: number) {
  if (n < 1024) return `${n} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let v = n / 1024
  let i = 0
  while (v >= 1024 && i < units.length - 1) (v /= 1024), i++
  return `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`
}

const card = 'rounded-2xl border border-stone-200 bg-white p-4 dark:border-stone-800 dark:bg-stone-900'
const badge = 'rounded-full px-2 py-0.5 text-[11px] font-medium'
const actionBtn = 'icon-btn disabled:opacity-40'
</script>

<template>
  <div class="mx-auto max-w-5xl space-y-6">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h1 class="text-xl font-semibold tracking-tight">Kelola pengguna</h1>
      <button class="btn-primary" @click="openInvite"><UserPlus class="size-4" /> Undang pengguna</button>
    </div>

    <div v-if="admin.metrics" class="grid grid-cols-2 gap-3 sm:grid-cols-4">
      <div :class="card">
        <p class="text-xs text-stone-500">Pengguna</p>
        <p class="text-2xl font-semibold">{{ admin.metrics.users.total }}</p>
        <p class="text-xs text-stone-500">{{ admin.metrics.users.admins }} admin · {{ admin.metrics.users.suspended }} ditangguhkan</p>
      </div>
      <div :class="card">
        <p class="text-xs text-stone-500">Catatan</p>
        <p class="text-2xl font-semibold">{{ admin.metrics.entries_total }}</p>
      </div>
      <div :class="card">
        <p class="text-xs text-stone-500">Penyimpanan foto</p>
        <p class="text-2xl font-semibold">{{ bytes(admin.metrics.storage_bytes) }}</p>
      </div>
      <div :class="card">
        <p class="text-xs text-stone-500">Sistem · v{{ admin.metrics.version }}</p>
        <p class="mt-1 flex flex-wrap gap-x-3 text-sm">
          <span v-for="(h, k) in admin.metrics.health" :key="k" :class="h.ok ? 'text-green-700 dark:text-green-400' : 'text-red-600'">
            {{ k === 'database' ? 'DB' : 'Redis' }} {{ h.ok ? `${h.latency_ms.toFixed(0)} ms` : 'mati' }}
          </span>
        </p>
        <p class="text-xs text-stone-500">{{ admin.metrics.websocket_connections }} koneksi realtime</p>
      </div>
    </div>

    <div class="flex flex-wrap gap-2">
      <label class="relative min-w-48 flex-1">
        <span class="sr-only">Cari pengguna</span>
        <Search class="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-stone-400" />
        <input v-model="admin.query.q" type="search" class="field pl-9" placeholder="Cari nama atau email" maxlength="100" />
      </label>
      <select v-model="admin.query.role" class="field w-auto" aria-label="Filter peran">
        <option :value="undefined">Semua peran</option>
        <option value="admin">Admin</option>
        <option value="user">Pengguna</option>
      </select>
      <select v-model="admin.query.status" class="field w-auto" aria-label="Filter status">
        <option :value="undefined">Semua status</option>
        <option value="active">Aktif</option>
        <option value="suspended">Ditangguhkan</option>
      </select>
    </div>

    <ul class="divide-y divide-stone-200 overflow-hidden rounded-2xl border border-stone-200 bg-white dark:divide-stone-800 dark:border-stone-800 dark:bg-stone-900">
      <li v-for="u in admin.users" :key="u.id" class="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3" :class="busy === u.id && 'opacity-60'">
        <span class="grid size-10 shrink-0 place-items-center rounded-full bg-stone-200 font-semibold text-stone-700 dark:bg-stone-800 dark:text-stone-200" aria-hidden="true">
          {{ u.name.slice(0, 1).toUpperCase() }}
        </span>
        <div class="min-w-0 flex-1">
          <p class="flex flex-wrap items-center gap-1.5 text-sm font-medium">
            <span class="truncate">{{ u.name }}</span>
            <span v-if="u.id === session.user?.id" :class="[badge, 'bg-stone-100 text-stone-600 dark:bg-stone-800 dark:text-stone-300']">Anda</span>
            <span v-if="u.role === 'admin'" :class="[badge, 'bg-accent-100 text-accent-800 dark:bg-accent-700/30 dark:text-accent-100']">Admin</span>
            <span v-if="u.status === 'suspended'" :class="[badge, 'bg-red-100 text-red-700 dark:bg-red-950 dark:text-red-300']">Ditangguhkan</span>
            <span v-if="!u.activated" :class="[badge, 'bg-amber-100 text-amber-800 dark:bg-amber-950 dark:text-amber-300']">Belum aktif</span>
          </p>
          <p class="truncate text-xs text-stone-500">{{ u.email }}</p>
          <p class="text-xs text-stone-500">
            Bergabung {{ date.format(new Date(u.created_at)) }} ·
            {{ u.last_login_at ? `Terakhir masuk ${dateTime.format(new Date(u.last_login_at))}` : 'Belum pernah masuk' }} ·
            {{ bytes(u.storage_bytes) }}
          </p>
        </div>
        <div v-if="u.id !== session.user?.id" class="flex items-center gap-0.5">
          <button
            :class="actionBtn"
            :disabled="busy === u.id"
            :title="u.role === 'admin' ? 'Jadikan pengguna biasa' : 'Jadikan admin'"
            :aria-label="u.role === 'admin' ? `Jadikan ${u.name} pengguna biasa` : `Jadikan ${u.name} admin`"
            @click="toggleRole(u)"
          >
            <ShieldOff v-if="u.role === 'admin'" class="size-4" /><ShieldCheck v-else class="size-4" />
          </button>
          <button
            :class="actionBtn"
            :disabled="busy === u.id"
            :title="u.status === 'active' ? 'Tangguhkan' : 'Aktifkan'"
            :aria-label="u.status === 'active' ? `Tangguhkan ${u.name}` : `Aktifkan ${u.name}`"
            @click="toggleStatus(u)"
          >
            <UserX v-if="u.status === 'active'" class="size-4" /><UserCheck v-else class="size-4" />
          </button>
          <button
            :class="actionBtn"
            :disabled="busy === u.id || u.status !== 'active'"
            :title="u.activated ? 'Kirim tautan reset kata sandi' : 'Kirim ulang tautan aktivasi'"
            :aria-label="`Kirim tautan kata sandi ke ${u.email}`"
            @click="sendReset(u)"
          >
            <KeyRound class="size-4" />
          </button>
          <button
            :class="[actionBtn, confirmDelete === u.id && '!w-auto !rounded-lg bg-red-600 px-2 !text-white hover:!bg-red-700']"
            :disabled="busy === u.id"
            :title="confirmDelete === u.id ? 'Klik lagi untuk menghapus permanen' : 'Hapus akun'"
            :aria-label="`Hapus akun ${u.email}`"
            @click="remove(u)"
          >
            <Trash2 class="size-4" /><span v-if="confirmDelete === u.id" class="text-xs font-medium">Hapus permanen?</span>
          </button>
        </div>
      </li>
      <li v-if="!admin.users.length && !admin.loading" class="px-4 py-10 text-center text-sm text-stone-500">Tidak ada pengguna yang cocok.</li>
    </ul>
    <div v-if="admin.cursor" class="text-center">
      <button class="btn-ghost" :disabled="admin.loading" @click="admin.more()">{{ admin.loading ? 'Memuat…' : 'Muat lebih banyak' }}</button>
    </div>

    <dialog
      ref="dialog"
      class="m-auto w-[min(28rem,calc(100vw-1rem))] rounded-2xl border border-stone-200 bg-white p-0 text-stone-900 shadow-2xl dark:border-stone-800 dark:bg-stone-900 dark:text-stone-100"
      aria-labelledby="invite-h"
    >
      <div class="flex items-center justify-between px-5 pt-4">
        <h2 id="invite-h" class="font-semibold">{{ invLink ? 'Undangan dibuat' : 'Undang pengguna' }}</h2>
        <button class="icon-btn -mr-2" aria-label="Tutup" @click="dialog?.close()"><X class="size-5" /></button>
      </div>
      <div v-if="invLink" class="space-y-3 px-5 py-4 text-sm">
        <p>Tautan aktivasi juga dikirim ke <strong>{{ inv.email }}</strong> (bila email server aktif). Berlaku 7 hari dan hanya bisa dipakai sekali.</p>
        <div class="flex gap-2">
          <input :value="invLink" readonly class="field font-mono text-xs" aria-label="Tautan aktivasi" @focus="($event.target as HTMLInputElement).select()" />
          <button class="btn-primary px-3" :aria-label="copied ? 'Tersalin' : 'Salin tautan'" @click="copyLink">
            <Check v-if="copied" class="size-4" /><Copy v-else class="size-4" />
          </button>
        </div>
        <p class="text-xs text-stone-500">Kirim hanya ke orangnya langsung: siapa pun yang memegang tautan ini bisa mengatur kata sandi akun tersebut.</p>
        <div class="text-right"><button class="btn-ghost" @click="dialog?.close()">Selesai</button></div>
      </div>
      <form v-else class="space-y-4 px-5 py-4" @submit.prevent="invite">
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Nama</span>
          <input v-model="inv.name" required maxlength="100" class="field" />
        </label>
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Email</span>
          <input v-model="inv.email" type="email" required maxlength="254" class="field" />
        </label>
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Peran</span>
          <select v-model="inv.role" class="field">
            <option value="user">Pengguna</option>
            <option value="admin">Admin</option>
          </select>
        </label>
        <p class="text-xs text-stone-500">Pengguna memilih kata sandinya sendiri lewat tautan; Anda tidak pernah tahu kata sandi maupun isi catatannya.</p>
        <p v-if="invError" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">{{ invError }}</p>
        <div class="flex justify-end gap-2">
          <button type="button" class="btn-ghost" @click="dialog?.close()">Batal</button>
          <button class="btn-primary" :disabled="invBusy">{{ invBusy ? 'Membuat…' : 'Buat undangan' }}</button>
        </div>
      </form>
    </dialog>
  </div>
</template>
