<script setup lang="ts">
import { useRouter } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'
import RecoveryKeyCard from '../../components/RecoveryKeyCard.vue'
import AuthCard from './AuthCard.vue'

const session = useSessionStore()
const router = useRouter()

async function done() {
  session.acknowledgeRecoveryKey()
  await router.replace('/')
}
</script>

<template>
  <AuthCard title="Simpan recovery key" subtitle="Ditampilkan sekali ini saja.">
    <RecoveryKeyCard v-if="session.recoveryKey" :recovery-key="session.recoveryKey" :email="session.user?.email" @done="done" />
  </AuthCard>
</template>
