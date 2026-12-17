import { inject, type InjectionKey } from 'vue'

import type { Services } from './ports'

export const SERVICES: InjectionKey<Services> = Symbol('services')

/** Dependency injection: works in components and in Pinia setup stores (app-level provide). */
export function useServices(): Services {
  const services = inject(SERVICES)
  if (!services) throw new Error('Services were not provided; see main.ts')
  return services
}
