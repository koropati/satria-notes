<script setup lang="ts">
import { onBeforeUnmount, watchEffect } from 'vue'
import { RouterView } from 'vue-router'

import { useUiStore } from '@/application/stores/ui'
import ToastHost from './components/ToastHost.vue'

const ui = useUiStore()
const media = window.matchMedia('(prefers-color-scheme: dark)')

function apply() {
  const dark = ui.theme === 'dark' || (ui.theme === 'system' && media.matches)
  document.documentElement.classList.toggle('dark', dark)
}

watchEffect(apply)
media.addEventListener('change', apply)
onBeforeUnmount(() => media.removeEventListener('change', apply))
</script>

<template>
  <RouterView />
  <ToastHost />
</template>
