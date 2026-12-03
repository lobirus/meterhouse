<script setup lang="ts">
import { ChevronDown, PanelLeft } from '@lucide/vue'
import { computed, ref, watchEffect } from 'vue'
import { useRouter } from 'vue-router'
import { api, type Role } from './api'
import { sections } from './pages'
import Account from './pages/Account.vue'
import Door from './pages/Door.vue'
import { label } from './filters'
import { is, loadMe, state } from './state'
import Find from './ui/Find.vue'
import Menu from './ui/Menu.vue'

const router = useRouter()
const unreachable = ref(false)
const account = ref(false)
const allowed = computed(() => is(...((router.currentRoute.value.meta.roles as Role[] | undefined) ?? ['admin', 'viewer', 'manager', 'user'])))
// Links from an invitation open the door even for someone already signed in.
const invited = ref(['/setup', '/join'].includes(location.pathname) && location.hash.length > 1)
const menu = computed(() => sections.map((s) => ({ ...s, pages: s.pages.filter((p) => is(...p.roles)) })))
const small = computed(() => state.preferences.smallMenu)
const themes = { '': 'Same as this computer', light: 'Light', dark: 'Dark' }

watchEffect(() => {
  if (state.me && !allowed.value) router.replace('/')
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
  <div v-else-if="state.me" class="shell" :class="{ small }">
    <header>
      <RouterLink to="/" class="brand"><img src="/icon.svg" alt="" width="22" height="22" /><span>Meterhouse</span></RouterLink>
      <div class="middle"><Find :pages="menu.flatMap((s) => s.pages)" /></div>
      <Menu right quiet title="Your account">
        <template #button><span class="who">{{ state.me.email.slice(0, 2).toUpperCase() }}</span><ChevronDown :size="14" /></template>
        <template #default="{ close }">
          <div class="about"><strong>{{ state.me.email }}</strong><small>{{ label(state.me.role) }}{{ state.me.team ? `, ${state.me.team}` : '' }}</small></div>
          <label class="field theme"><span>Appearance</span>
            <select :value="state.preferences.theme ?? ''" @change="state.preferences.theme = (($event.target as HTMLSelectElement).value || undefined) as 'light' | undefined"><option v-for="(title, id) in themes" :key="id" :value="id">{{ title }}</option></select>
          </label>
          <button type="button" class="item" @click="close(); account = true">Change password</button>
          <button type="button" class="item" @click="signOut">Sign out</button>
          <p class="faint small">Meterhouse {{ state.version }}</p>
        </template>
      </Menu>
    </header>
    <nav aria-label="Main">
      <section v-for="s in menu" :key="s.title">
        <h2>{{ s.title }}</h2>
        <RouterLink v-for="p in s.pages" :key="p.path" :to="p.path" :title="small ? p.title : undefined"><component :is="p.icon" :size="16" /><span>{{ p.title }}</span></RouterLink>
      </section>
      <button type="button" class="fold" :title="small ? 'Show names' : 'Only icons'" @click="state.preferences.smallMenu = !small"><PanelLeft :size="16" /><span>Collapse</span></button>
    </nav>
    <main><RouterView v-if="allowed" /></main>
    <div id="beside" />
    <Account v-if="account" @close="account = false" />
  </div>
  <p v-if="state.notice" class="notice" role="status">{{ state.notice }}</p>
</template>

<style scoped>
.shell { display: grid; grid-template: 48px 1fr / 208px minmax(0, 1fr) auto; min-height: 100vh; }
.shell.small { grid-template-columns: 53px minmax(0, 1fr) auto; }
#beside { position: sticky; z-index: 12; top: 48px; height: calc(100vh - 48px); }
header { position: sticky; z-index: 15; top: 0; grid-column: 1 / -1; display: grid; grid-template-columns: 208px 1fr auto; align-items: center; padding: 0 12px 0 0; background: var(--bar); color: #fff; border-bottom: 1px solid light-dark(transparent, var(--line)); }
.brand { display: flex; align-items: center; gap: 9px; padding-left: 15px; color: #fff; font-size: 15px; font-weight: 600; text-decoration: none; }
.middle { display: flex; padding: 0 20px; }
header :deep(.icon) { display: flex; gap: 4px; width: auto; padding: 0 4px; color: #fff; }
header :deep(.icon:hover) { background: rgb(255 255 255 / 0.12); }
.who { display: grid; place-items: center; width: 28px; height: 28px; border-radius: 50%; background: #2f6fd6; font-size: 11px; font-weight: 600; }
.about { display: grid; padding: 8px; }
.about small { color: var(--ink-2); }
.theme { padding: 8px; margin-bottom: 4px; border-block: 1px solid var(--line); }
header p { padding: 8px; }
nav { position: sticky; top: 48px; display: flex; flex-direction: column; gap: 14px; height: calc(100vh - 48px); padding: 14px 8px 8px; overflow-y: auto; border-right: 1px solid var(--line); background: var(--surface); }
nav h2 { padding: 0 10px 4px; color: var(--ink-3); font-size: 11px; font-weight: 600; }
nav a, .fold { display: flex; align-items: center; gap: 10px; width: 100%; min-height: 32px; padding: 0 10px; border: 0; border-radius: var(--radius); background: none; color: var(--ink-2); font-weight: 500; text-decoration: none; white-space: nowrap; cursor: pointer; }
nav a:hover, .fold:hover { background: var(--hover); color: var(--ink); }
nav a.router-link-exact-active { background: var(--accent-wash); color: var(--accent); }
nav svg { flex: none; }
.fold { margin-top: auto; }
.small nav h2, .small nav span { display: none; }
.small nav section + section { padding-top: 14px; border-top: 1px solid var(--line); }
main { width: 100%; padding: 18px 20px 48px; }

/* Without room for both, the panel covers the page. */
@media (max-width: 1100px) { #beside { position: fixed; right: 0; } }
@media (max-width: 860px) {
  #beside { z-index: 16; top: 0; height: auto; }
  #beside:not(:empty) { bottom: 0; }
  .shell, .shell.small { display: block; }
  header { grid-template-columns: auto 1fr auto; min-height: 48px; }
  .middle { padding: 0 10px; }
  .middle :deep(kbd), .brand span { display: none; }
  nav { position: static; flex-direction: row; gap: 0; height: auto; padding: 4px 8px; overflow-x: auto; border-right: 0; border-bottom: 1px solid var(--line); }
  nav section { display: flex; }
  nav h2, .fold { display: none; }
  .small nav span { display: inline; }
  .small nav section + section { padding: 0; border: 0; }
  nav a { min-height: 40px; }
  main { padding: 14px 12px 48px; }
}
</style>
