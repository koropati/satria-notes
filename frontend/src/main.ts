// Composition root: the only place where infrastructure adapters are chosen and injected.
import { createPinia } from 'pinia'
import { createApp } from 'vue'

import { SERVICES } from '@/application/container'
import type { Services } from '@/application/ports'
import { HttpAuthGateway, HttpEntryRepository, HttpLabelRepository } from '@/infrastructure/api'
import { HttpClient } from '@/infrastructure/http'
import { LocalPreferenceStore } from '@/infrastructure/prefs'
import { WsRealtimeChannel } from '@/infrastructure/realtime'
import App from '@/presentation/App.vue'
import { router } from '@/presentation/router'
import './styles.css'

const clientId = crypto.randomUUID()
const http = new HttpClient(import.meta.env.VITE_API_BASE ?? '', clientId)

const services: Services = {
  auth: new HttpAuthGateway(http),
  entries: new HttpEntryRepository(http),
  labels: new HttpLabelRepository(http),
  realtime: new WsRealtimeChannel(http),
  prefs: new LocalPreferenceStore(),
  clientId,
}

createApp(App).provide(SERVICES, services).use(createPinia()).use(router).mount('#app')
