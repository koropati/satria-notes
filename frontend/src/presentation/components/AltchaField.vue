<script setup lang="ts">
// Self-hosted proof-of-work CAPTCHA (ALTCHA). Solves automatically in a Web Worker; each
// solution is single-use on the server, so call `reset()` after every submit attempt.
import 'altcha'
import { onBeforeUnmount, onMounted, ref } from 'vue'

const props = defineProps<{ challengeUrl: string }>()
const payload = defineModel<string>({ default: '' })

interface AltchaWidget extends HTMLElement {
  reset(): void
  verify(): void
}

const el = ref<AltchaWidget | null>(null)

function onState(e: Event) {
  const detail = (e as CustomEvent<{ state: string; payload?: string }>).detail
  payload.value = detail.state === 'verified' ? (detail.payload ?? '') : ''
}

onMounted(() => el.value?.addEventListener('statechange', onState))
onBeforeUnmount(() => el.value?.removeEventListener('statechange', onState))

defineExpose({
  reset() {
    payload.value = ''
    el.value?.reset()
    el.value?.verify()
  },
})
</script>

<template>
  <altcha-widget
    ref="el"
    :challenge="props.challengeUrl"
    auto="onload"
    hidefooter
    class="block [--altcha-max-width:100%] [--altcha-border-radius:0.5rem]"
  />
</template>
