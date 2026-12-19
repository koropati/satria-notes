<script setup lang="ts">
import { computed } from 'vue'

import { useProfileStore } from '@/application/stores/profile'
import { useSessionStore } from '@/application/stores/session'

const props = withDefaults(defineProps<{ size?: string }>(), { size: 'size-9 text-sm' })
const session = useSessionStore()
const profile = useProfileStore()
const initial = computed(() => session.user?.name.trim().slice(0, 1).toUpperCase() ?? '')
</script>

<template>
  <img v-if="profile.avatarUrl" :src="profile.avatarUrl" alt="" class="shrink-0 rounded-full object-cover" :class="props.size" />
  <span v-else class="grid shrink-0 place-items-center rounded-full bg-accent-500 font-semibold text-white" :class="props.size" aria-hidden="true">
    {{ initial }}
  </span>
</template>
