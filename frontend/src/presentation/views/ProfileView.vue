<script setup lang="ts">
// Own account: photo, name/email, password. Everything sensitive is derived or encrypted on
// this device; the server only sees the auth key and ciphertext.
import { Bell, Camera, KeyRound, Trash2, UserRound } from '@lucide/vue'
import { computed, onMounted, ref } from 'vue'

import { useNotificationsStore } from '@/application/stores/notifications'
import { useProfileStore } from '@/application/stores/profile'
import { useSessionStore } from '@/application/stores/session'
import { useUiStore } from '@/application/stores/ui'
import UserAvatar from '../components/UserAvatar.vue'

const session = useSessionStore()
const profile = useProfileStore()
const ui = useUiStore()
const message = (e: unknown) => (e instanceof Error ? e.message : 'Gagal')

// --- Reminder notifications (this device) ----------------------------------------------------
const notif = useNotificationsStore()
const notifBusy = ref(false)
onMounted(() => void notif.refresh())

async function toggleNotifications() {
  notifBusy.value = true
  try {
    if (notif.status === 'on') await notif.disable()
    else if ((await notif.enable()) === 'on') ui.toast('Notifikasi pengingat aktif di perangkat ini.')
  } catch (e) {
    ui.toast(message(e), 'error')
  } finally {
    notifBusy.value = false
  }
}

// --- Photo ---------------------------------------------------------------------------------
const fileInput = ref<HTMLInputElement | null>(null)
const photoBusy = ref(false)

async function pickPhoto(e: Event) {
  const input = e.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file) return
  if (file.size > 20 * 1024 * 1024) return ui.toast('Gambar maksimal 20 MB.', 'error')
  photoBusy.value = true
  try {
    await profile.setAvatar(file)
    ui.toast('Foto profil diperbarui.')
  } catch (err) {
    ui.toast(message(err), 'error')
  } finally {
    photoBusy.value = false
  }
}

async function removePhoto() {
  photoBusy.value = true
  try {
    await profile.removeAvatar()
    ui.toast('Foto profil dihapus.')
  } catch (err) {
    ui.toast(message(err), 'error')
  } finally {
    photoBusy.value = false
  }
}

// --- Name & email --------------------------------------------------------------------------
const name = ref(session.user?.name ?? '')
const email = ref(session.user?.email ?? '')
const emailPassword = ref('')
const infoBusy = ref(false)
const infoError = ref('')
const emailChanged = computed(() => email.value.trim().toLowerCase() !== session.user?.email)
const infoDirty = computed(() => name.value.trim() !== session.user?.name || emailChanged.value)

async function saveInfo() {
  infoBusy.value = true
  infoError.value = ''
  try {
    await profile.update(name.value.trim(), email.value.trim(), emailChanged.value ? emailPassword.value : undefined)
    name.value = session.user?.name ?? ''
    email.value = session.user?.email ?? ''
    emailPassword.value = ''
    ui.toast('Profil disimpan.')
  } catch (e) {
    infoError.value = message(e)
  } finally {
    infoBusy.value = false
  }
}

// --- Password ------------------------------------------------------------------------------
const current = ref('')
const next = ref('')
const confirm = ref('')
const pwBusy = ref(false)
const pwError = ref('')

async function changePassword() {
  if (next.value !== confirm.value) {
    pwError.value = 'Kedua kata sandi baru tidak sama.'
    return
  }
  pwBusy.value = true
  pwError.value = ''
  try {
    await profile.changePassword(current.value, next.value)
    current.value = next.value = confirm.value = ''
    ui.toast('Kata sandi diganti. Perangkat lain sudah dikeluarkan.')
  } catch (e) {
    pwError.value = message(e)
  } finally {
    pwBusy.value = false
  }
}

const card = 'rounded-2xl border border-stone-200 bg-white p-5 sm:p-6 dark:border-stone-800 dark:bg-stone-900'
const errorClass = 'rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300'
</script>

<template>
  <div class="mx-auto max-w-2xl space-y-6">
    <h1 class="text-xl font-semibold tracking-tight">Profil &amp; keamanan</h1>

    <section :class="card" aria-labelledby="photo-h">
      <h2 id="photo-h" class="mb-4 flex items-center gap-2 font-medium"><Camera class="size-4" /> Foto profil</h2>
      <div class="flex flex-wrap items-center gap-5">
        <UserAvatar size="size-24 text-3xl" />
        <div class="space-y-2">
          <div class="flex flex-wrap gap-2">
            <button class="btn-primary" :disabled="photoBusy" @click="fileInput?.click()">
              {{ photoBusy ? 'Memproses…' : session.user?.avatar_version ? 'Ganti foto' : 'Unggah foto' }}
            </button>
            <button v-if="session.user?.avatar_version" class="btn-ghost" :disabled="photoBusy" @click="removePhoto">
              <Trash2 class="size-4" /> Hapus
            </button>
          </div>
          <p class="text-xs text-stone-500">Dipotong persegi, diperkecil, dan dienkripsi di perangkat ini.</p>
        </div>
        <input ref="fileInput" type="file" accept="image/*" class="hidden" @change="pickPhoto" />
      </div>
    </section>

    <section :class="card" aria-labelledby="info-h">
      <h2 id="info-h" class="mb-4 flex items-center gap-2 font-medium"><UserRound class="size-4" /> Data diri</h2>
      <form class="space-y-4" @submit.prevent="saveInfo">
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Nama</span>
          <input v-model="name" required maxlength="100" autocomplete="name" class="field" />
        </label>
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Email</span>
          <input v-model="email" type="email" required maxlength="254" autocomplete="email" class="field" />
        </label>
        <label v-if="emailChanged" class="block">
          <span class="mb-1 block text-sm font-medium">Kata sandi saat ini</span>
          <input v-model="emailPassword" type="password" required autocomplete="current-password" class="field" />
          <span class="mt-1 block text-xs text-stone-500">Dibutuhkan untuk mengganti email masuk.</span>
        </label>
        <p v-if="infoError" :class="errorClass" role="alert">{{ infoError }}</p>
        <button class="btn-primary" :disabled="infoBusy || !infoDirty || !name.trim()">
          {{ infoBusy ? 'Menyimpan…' : 'Simpan' }}
        </button>
      </form>
    </section>

    <section :class="card" aria-labelledby="notif-h">
      <h2 id="notif-h" class="mb-1 flex items-center gap-2 font-medium"><Bell class="size-4" /> Notifikasi pengingat</h2>
      <p class="mb-4 text-sm text-stone-500">
        Berlaku untuk perangkat ini saja. Judul catatan dibuka di perangkat; layanan notifikasi tidak bisa membacanya.
      </p>
      <p v-if="notif.status === 'unsupported'" class="text-sm text-stone-600 dark:text-stone-400">
        Tidak tersedia di browser ini. Di iPhone/iPad, pasang dulu aplikasinya: Bagikan → Tambahkan ke Layar Utama, lalu buka dari ikon itu.
      </p>
      <p v-else-if="notif.status === 'denied'" class="text-sm text-stone-600 dark:text-stone-400">
        Notifikasi diblokir. Izinkan lewat pengaturan situs di browser, lalu muat ulang halaman ini.
      </p>
      <button v-else class="btn-primary" :disabled="notifBusy || notif.status === 'unknown'" @click="toggleNotifications">
        {{ notifBusy ? 'Memproses…' : notif.status === 'on' ? 'Matikan notifikasi' : 'Aktifkan notifikasi' }}
      </button>
    </section>

    <section :class="card" aria-labelledby="pw-h">
      <h2 id="pw-h" class="mb-1 flex items-center gap-2 font-medium"><KeyRound class="size-4" /> Ganti kata sandi</h2>
      <p class="mb-4 text-sm text-stone-500">Catatan tetap utuh. Recovery key lama tetap berlaku. Perangkat lain akan dikeluarkan.</p>
      <form class="space-y-4" @submit.prevent="changePassword">
        <input :value="session.user?.email" autocomplete="username" class="hidden" readonly />
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Kata sandi saat ini</span>
          <input v-model="current" type="password" required autocomplete="current-password" class="field" />
        </label>
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Kata sandi baru</span>
          <input v-model="next" type="password" required minlength="8" maxlength="128" autocomplete="new-password" class="field" />
        </label>
        <label class="block">
          <span class="mb-1 block text-sm font-medium">Ulangi kata sandi baru</span>
          <input v-model="confirm" type="password" required autocomplete="new-password" class="field" />
        </label>
        <p v-if="pwError" :class="errorClass" role="alert">{{ pwError }}</p>
        <button class="btn-primary" :disabled="pwBusy || !current || next.length < 8">
          {{ pwBusy ? 'Memproses…' : 'Ganti kata sandi' }}
        </button>
      </form>
    </section>
  </div>
</template>
