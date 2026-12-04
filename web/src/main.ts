import '@fontsource-variable/geist'
import '@fontsource-variable/geist-mono'
import './style.css'

import { createApp } from 'vue'
import { createRouter, createWebHistory } from 'vue-router'
import App from './App.vue'
import { sections } from './pages'

const router = createRouter({
  history: createWebHistory(),
  // Filters change the address too, and should not move the page.
  scrollBehavior: (to, from) => (to.path === from.path ? undefined : { top: 0 }),
  routes: [
    ...sections.flatMap((s) => s.pages).map(({ path, title, roles, page }) => ({ path, component: page, meta: { title, roles } })),
    { path: '/start', component: () => import('./pages/Start.vue'), meta: { title: 'Get started' } },
    // The door opens on these instead of a page.
    { path: '/:door(setup|join)', component: { render: () => null } },
    { path: '/:rest(.*)', redirect: '/' },
  ],
})
router.afterEach((to) => {
  document.title = to.meta.title ? `${to.meta.title} · Meterhouse` : 'Meterhouse'
})

createApp(App).use(router).mount('#app')
