import '@fontsource/ibm-plex-mono/latin-400.css'
import '@fontsource/ibm-plex-sans/latin-400.css'
import '@fontsource/ibm-plex-sans/latin-500.css'
import '@fontsource/ibm-plex-sans/latin-600.css'
import '@fontsource/ibm-plex-sans/latin-ext-400.css'
import '@fontsource/ibm-plex-sans/latin-ext-500.css'
import '@fontsource/ibm-plex-sans/latin-ext-600.css'
import './style.css'

import { createApp } from 'vue'
import { createRouter, createWebHistory } from 'vue-router'
import App from './App.vue'

const page = (path: string, title: string, component: () => Promise<unknown>, admin = false) => ({
  path,
  component: component as never,
  meta: { title, admin },
})

const router = createRouter({
  history: createWebHistory(),
  scrollBehavior: () => ({ top: 0 }),
  routes: [
    page('/', 'Overview', () => import('./pages/Overview.vue')),
    page('/requests', 'Requests', () => import('./pages/Requests.vue')),
    page('/keys', 'Keys', () => import('./pages/Keys.vue')),
    page('/subscriptions', 'Subscriptions', () => import('./pages/Subscriptions.vue')),
    page('/providers', 'Providers', () => import('./pages/Providers.vue'), true),
    page('/models', 'Models', () => import('./pages/Models.vue')),
    page('/people', 'People', () => import('./pages/People.vue'), true),
    page('/start', 'Get started', () => import('./pages/Start.vue')),
    // The door opens on these instead of a page.
    { path: '/:door(setup|join)', component: { render: () => null } },
    { path: '/:rest(.*)', redirect: '/' },
  ],
})
router.afterEach((to) => {
  document.title = to.meta.title ? `${to.meta.title} · Meterhouse` : 'Meterhouse'
})

createApp(App).use(router).mount('#app')
