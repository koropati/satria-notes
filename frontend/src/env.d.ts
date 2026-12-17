/// <reference types="vite/client" />
declare module '*.vue' {
  import type { DefineComponent } from 'vue'
  const component: DefineComponent<object, object, unknown>
  export default component
}
interface ImportMetaEnv {
  /** API origin for Tauri/native builds; empty = same origin (web/PWA). */
  readonly VITE_API_BASE?: string
}
