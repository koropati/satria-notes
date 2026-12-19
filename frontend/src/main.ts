// Composition root: the only place where infrastructure adapters are chosen and injected.
import { createPinia } from 'pinia'
import { createApp } from 'vue'

import { SERVICES } from '@/application/container'
import type { Services } from '@/application/ports'
import { HttpAdminGateway, HttpProfileGateway } from '@/infrastructure/account'
import { EncryptedEntryRepository, EncryptedLabelRepository, HttpAuthGateway } from '@/infrastructure/api'
import { HttpClient } from '@/infrastructure/http'
import { KeyRing } from '@/infrastructure/keyring'
import { LocalPreferenceStore } from '@/infrastructure/prefs'
import { WebPushNotifications } from '@/infrastructure/push'
import { WsRealtimeChannel } from '@/infrastructure/realtime'
import App from '@/presentation/App.vue'
import { router } from '@/presentation/router'
import './styles.css'

const clientId = crypto.randomUUID()
const http = new HttpClient(import.meta.env.VITE_API_BASE ?? '', clientId)
// One key ring shared by the auth gateway (fills it) and the repositories (encrypt/decrypt).
const keys = new KeyRing()

const services: Services = {
  auth: new HttpAuthGateway(http, keys),
  profile: new HttpProfileGateway(http, keys),
  notifications: new WebPushNotifications(http),
  admin: new HttpAdminGateway(http),
  entries: new EncryptedEntryRepository(http, keys),
  labels: new EncryptedLabelRepository(http, keys),
  realtime: new WsRealtimeChannel(http),
  prefs: new LocalPreferenceStore(),
  clientId,
}

createApp(App).provide(SERVICES, services).use(createPinia()).use(router).mount('#app')
