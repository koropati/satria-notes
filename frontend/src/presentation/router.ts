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
        { path: 'archive', name: 'archive', component: () => import('./views/NotesView.vue'), props: { view: 'archived' } },
        { path: 'trash', name: 'trash', component: () => import('./views/NotesView.vue'), props: { view: 'trash' } },
        {
          path: 'label/:label',
          name: 'label',
          component: () => import('./views/NotesView.vue'),
          props: (r) => ({ view: 'active', label: String(r.params.label) }),
        },
      ],
    },
    { path: '/login', name: 'login', component: () => import('./views/auth/LoginView.vue'), meta: { guest: true } },
    { path: '/register', name: 'register', component: () => import('./views/auth/RegisterView.vue'), meta: { guest: true } },
    { path: '/forgot-password', name: 'forgot', component: () => import('./views/auth/ForgotView.vue'), meta: { guest: true } },
    // Link from the reset email; works whether or not someone is signed in.
    { path: '/reset-password', name: 'reset', component: () => import('./views/auth/ResetView.vue') },
    { path: '/:pathMatch(.*)*', redirect: '/' },
  ],
})

router.beforeEach(async (to) => {
  const session = useSessionStore()
  await session.restore()
  const signedIn = session.status === 'authenticated'
  if (to.meta.auth && !signedIn) return { name: 'login', query: to.fullPath !== '/' ? { next: to.fullPath } : {} }
  if (to.meta.guest && signedIn) return { name: 'notes' }
})
