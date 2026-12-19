import { createRouter, createWebHistory } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'

export const router = createRouter({
  history: createWebHistory(),
  routes: [
    {
      path: '/',
      component: () => import('./layouts/AppShell.vue'),
      meta: { auth: true },
      children: [
        { path: '', name: 'notes', component: () => import('./views/NotesView.vue'), props: { view: 'active' } },
        { path: 'reminders', name: 'reminders', component: () => import('./views/NotesView.vue'), props: { view: 'reminders' } },
        { path: 'archive', name: 'archive', component: () => import('./views/NotesView.vue'), props: { view: 'archived' } },
        { path: 'trash', name: 'trash', component: () => import('./views/NotesView.vue'), props: { view: 'trash' } },
        {
          path: 'label/:label',
          name: 'label',
          component: () => import('./views/NotesView.vue'),
          props: (r) => ({ view: 'active', label: String(r.params.label) }),
        },
        { path: 'settings', name: 'settings', component: () => import('./views/ProfileView.vue') },
        { path: 'admin', name: 'admin', component: () => import('./views/AdminView.vue'), meta: { admin: true } },
      ],
    },
    { path: '/login', name: 'login', component: () => import('./views/auth/LoginView.vue'), meta: { guest: true } },
    { path: '/register', name: 'register', component: () => import('./views/auth/RegisterView.vue'), meta: { guest: true } },
    { path: '/forgot-password', name: 'forgot', component: () => import('./views/auth/ForgotView.vue'), meta: { guest: true } },
    { path: '/unlock', name: 'unlock', component: () => import('./views/auth/UnlockView.vue'), meta: { locked: true } },
    { path: '/recovery-key', name: 'recovery-key', component: () => import('./views/auth/RecoveryKeyView.vue') },
    // Link from the reset email; works whether or not someone is signed in.
    { path: '/reset-password', name: 'reset', component: () => import('./views/auth/ResetView.vue') },
    { path: '/:pathMatch(.*)*', redirect: '/' },
  ],
})

router.beforeEach(async (to) => {
  const session = useSessionStore()
  await session.restore()
  if (to.name === 'reset') return
  // A just-issued recovery key must be seen (and saved) before anything else.
  if (session.recoveryKey) return to.name === 'recovery-key' ? undefined : { name: 'recovery-key' }
  if (to.name === 'recovery-key') return { name: 'notes' }
  if (session.status === 'locked') return to.name === 'unlock' ? undefined : { name: 'unlock' }
  if (to.meta.locked) return { name: session.status === 'authenticated' ? 'notes' : 'login' }
  const signedIn = session.status === 'authenticated'
  if (to.meta.auth && !signedIn) return { name: 'login', query: to.fullPath !== '/' ? { next: to.fullPath } : {} }
  if (to.meta.guest && signedIn) return { name: 'notes' }
  if (to.meta.admin && !session.isAdmin) return { name: 'notes' }
})
