<script setup lang="ts">
import { computed, ref, watchEffect } from 'vue'
import { useRouter } from 'vue-router'
import { api } from './api'
import Account from './pages/Account.vue'
import Door from './pages/Door.vue'
import { loadMe, state } from './state'

const router = useRouter()
const unreachable = ref(false)
const account = ref(false)
const admin = computed(() => state.me?.role === 'admin')
// Links from an invitation open the door even for someone already signed in.
const invited = ref(['/setup', '/join'].includes(location.pathname) && location.hash.length > 1)
const pages = computed(() => router.getRoutes().filter((r) => r.meta.title && r.path !== '/start' && (admin.value || !r.meta.admin)))

watchEffect(() => {
  if (state.me && !admin.value && router.currentRoute.value.meta.admin) router.replace('/')
})

async function load() {
  try {
    await loadMe()
    unreachable.value = false
  } catch {
    unreachable.value = true
    setTimeout(load, 3000)
  }
}
load()

async function entered(path: string) {
  invited.value = false
  await loadMe()
  router.replace(path)
}

async function signOut() {
  await api('logout', 'POST')
  location.assign('/')
}
</script>

<template>
  <p v-if="unreachable" class="empty">Meterhouse cannot be reached. Trying again…</p>
  <Door v-else-if="state.loaded && (!state.me || invited)" @entered="entered" />
  <div v-else-if="state.me" class="shell">
    <header>
      <RouterLink to="/" class="brand"><img src="/icon.svg" alt="" width="26" height="26" />Meterhouse</RouterLink>
      <nav aria-label="Main">
        <RouterLink v-for="p in pages" :key="p.path" :to="p.path">{{ p.meta.title }}</RouterLink>
      </nav>
      <div class="me">
        <span :title="state.me.email">{{ state.me.email }}</span>
        <div>
          <button class="link" @click="account = true">Password</button>
          <button class="link" @click="signOut">Sign out</button>
        </div>
      </div>
    </header>
    <main><RouterView v-if="admin || !$route.meta.admin" /></main>
    <Account v-if="account" @close="account = false" />
  </div>
  <p v-if="state.notice" class="notice" role="status">{{ state.notice }}</p>
</template>

<style scoped>
.shell { display: grid; grid-template-columns: 220px minmax(0, 1fr); min-height: 100vh; }
header { position: sticky; top: 0; display: flex; flex-direction: column; height: 100vh; padding: 20px 12px; border-right: 1px solid var(--line); background: var(--surface); }
.brand { display: flex; align-items: center; gap: 10px; padding: 0 10px 20px; color: var(--ink); font-size: 16px; font-weight: 600; text-decoration: none; }
nav { display: grid; gap: 2px; }
nav a { padding: 8px 10px; border-radius: 6px; color: var(--ink-2); font-weight: 500; text-decoration: none; white-space: nowrap; }
nav a:hover { color: var(--ink); }
nav a.router-link-exact-active { background: var(--accent-wash); color: var(--ink); }
.me { margin-top: auto; padding: 0 10px; font-size: 13px; }
.me > span { display: block; overflow: hidden; text-overflow: ellipsis; }
.me .link { color: var(--ink-2); margin-right: 14px; }
main { width: 100%; max-width: 1200px; margin: 0 auto; padding: 36px 32px 80px; }

@media (max-width: 860px) {
  .shell { display: block; }
  header { position: static; display: grid; grid-template-columns: auto 1fr; align-items: center; height: auto; padding: 12px 16px 0; border-right: 0; border-bottom: 1px solid var(--line); }
  .brand { padding: 0; }
  .me { grid-area: 1 / 2; margin: 0; padding: 0; text-align: right; }
  .me > span { display: none; }
  .me .link { margin: 0 0 0 14px; padding: 8px 0; }
  nav { grid-column: 1 / -1; display: flex; margin: 8px -16px 0; padding: 0 8px 8px; overflow-x: auto; }
  nav a { padding: 10px; }
  main { padding: 24px 16px 64px; }
}
</style>
