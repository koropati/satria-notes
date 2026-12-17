<script setup lang="ts">
defineProps<{ title: string; subtitle?: string }>()
</script>

<template>
  <main class="flex min-h-dvh items-center justify-center px-4 py-10">
    <div class="w-full max-w-sm">
      <div class="mb-8 flex items-center gap-3">
        <img src="/icon.svg" alt="" class="size-10" />
        <span class="text-lg font-semibold tracking-tight">Satria Notes</span>
      </div>
      <h1 class="text-2xl font-semibold tracking-tight">{{ title }}</h1>
      <p v-if="subtitle" class="mt-1 text-sm text-stone-500 dark:text-stone-400">{{ subtitle }}</p>
      <div class="mt-6">
        <slot />
      </div>
    </div>
  </main>
</template>
