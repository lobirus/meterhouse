<script setup lang="ts">
import { ChevronsUpDown, Menu as MenuIcon, PanelLeft, X } from '@lucide/vue'
import { computed, ref, watchEffect } from 'vue'
import { useRouter } from 'vue-router'
import { api, type Role } from './api'
import { sections } from './pages'
import Account from './pages/Account.vue'
import Door from './pages/Door.vue'
import { label } from './filters'
import { is, loadMe, state } from './state'
import Find from './ui/Find.vue'
import Mark from './ui/Mark.vue'
import Menu from './ui/Menu.vue'

const router = useRouter()
const unreachable = ref(false)
const account = ref(false)
const allowed = computed(() => is(...((router.currentRoute.value.meta.roles as Role[] | undefined) ?? ['admin', 'viewer', 'manager', 'user'])))
// Links from an invitation open the door even for someone already signed in.
const invited = ref(['/setup', '/join'].includes(location.pathname) && location.hash.length > 1)
const menu = computed(() => sections.map((s) => ({ ...s, pages: s.pages.filter((p) => is(...p.roles)) })).filter((s) => s.pages.length))
const small = computed(() => state.preferences.smallMenu)
const themes = { '': 'System', light: 'Light', dark: 'Dark' }
/** On a phone, the menu is closed until someone opens it. */
const opened = ref(false)
router.afterEach((to, from) => { if (to.path !== from.path) opened.value = false })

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
  <div v-else-if="state.me" class="shell" :class="{ small, opened }">
    <a class="skip" href="#main">Skip to content</a>
    <header>
      <div class="top">
        <RouterLink to="/" class="brand" :title="small ? 'Meterhouse' : undefined"><Mark /><span>Meterhouse</span></RouterLink>
        <button type="button" class="icon fold" :aria-label="small ? 'Show names' : 'Only icons'" :title="small ? 'Show names' : 'Only icons'" @click="state.preferences.smallMenu = !small"><PanelLeft :size="16" /></button>
        <button type="button" class="icon open" :aria-label="opened ? 'Close the menu' : 'Menu'" :aria-expanded="opened" @click="opened = !opened"><X v-if="opened" :size="18" /><MenuIcon v-else :size="18" /></button>
      </div>
      <Find :pages="menu.flatMap((s) => s.pages)" :small="small" />
      <nav aria-label="Main">
        <section v-for="s in menu" :key="s.title">
          <h2>{{ s.title }}</h2>
          <RouterLink v-for="p in s.pages" :key="p.path" :to="p.path" :title="small ? p.title : undefined"><component :is="p.icon" :size="16" :stroke-width="1.75" /><span>{{ p.title }}</span></RouterLink>
        </section>
      </nav>
      <a v-if="state.update" class="update" href="https://github.com/lobirus/meterhouse/releases/latest" target="_blank" rel="noopener" :title="`Meterhouse ${state.update} is out`">Version {{ state.update }} is out</a>
      <Menu up quiet title="Your account" class="account">
        <template #button><span class="who">{{ state.me.email[0]!.toUpperCase() }}</span><span class="name">{{ state.me.email }}</span><ChevronsUpDown :size="14" /></template>
        <template #default="{ close }">
          <div class="about"><strong>{{ state.me.email }}</strong><small>{{ label(state.me.role) }}{{ state.me.team ? `, ${state.me.team}` : '' }}</small></div>
          <div class="theme"><span id="theme">Theme</span>
            <div class="tabs" role="group" aria-labelledby="theme"><button v-for="(title, id) in themes" :key="id" type="button" :aria-pressed="(state.preferences.theme ?? '') === id" @click="state.preferences.theme = (id || undefined) as 'light' | undefined">{{ title }}</button></div>
          </div>
          <button type="button" class="item" @click="close(); account = true">Change password</button>
          <button type="button" class="item" @click="signOut">Sign out</button>
          <p class="faint small">Meterhouse {{ state.version }}</p>
        </template>
      </Menu>
    </header>
    <div id="filters" />
    <main id="main" tabindex="-1"><RouterView v-if="allowed" /></main>
    <div id="beside" />
    <Account v-if="account" @close="account = false" />
  </div>
  <p v-if="state.notice" class="notice" role="status">{{ state.notice }}</p>
</template>

<style scoped>
.shell { display: grid; grid-template-columns: 224px auto minmax(0, 1fr) auto; min-height: 100vh; }
.shell.small { grid-template-columns: 57px auto minmax(0, 1fr) auto; }
.skip { position: absolute; z-index: 40; top: -80px; left: 8px; padding: 8px 12px; border-radius: var(--radius); background: var(--solid); color: var(--on-solid); }
.skip:focus { top: 8px; }
#beside, #filters { position: sticky; z-index: 12; top: 0; height: 100vh; }
header { position: sticky; z-index: 15; top: 0; display: flex; flex-direction: column; gap: 12px; height: 100vh; padding: 12px; border-right: 1px solid var(--line); }
.top { display: flex; align-items: center; justify-content: space-between; min-height: 28px; }
.brand { display: flex; align-items: center; gap: 8px; padding-left: 8px; color: var(--ink); font-size: 14px; font-weight: 600; letter-spacing: -0.01em; text-decoration: none; }
.brand svg { flex: none; width: 18px; height: 18px; }
.open { display: none; }
nav { display: flex; flex: 1; flex-direction: column; gap: 16px; margin: 0 -12px; padding: 0 12px; overflow-y: auto; }
nav h2 { padding: 0 8px 4px; color: var(--ink-3); font-size: 12px; font-weight: 500; }
nav a { display: flex; align-items: center; gap: 8px; min-height: 30px; padding: 0 8px; border-radius: var(--radius); color: var(--ink-2); font-weight: 500; text-decoration: none; white-space: nowrap; transition: background var(--ease), color var(--ease); }
nav a:hover { background: var(--fill-2); color: var(--ink); }
nav a.router-link-exact-active { background: var(--solid); color: var(--on-solid); }
nav svg { flex: none; }
.update { padding: 8px; border: 1px solid var(--line-2); border-radius: var(--radius); font-size: 12px; }
.account :deep(> button) { display: flex; justify-content: start; gap: 8px; width: 100%; height: 36px; padding: 0 8px 0 4px; color: var(--ink-2); }
.account { width: 100%; }
.account svg { flex: none; margin-left: auto; }
.who { display: grid; flex: none; place-items: center; width: 24px; height: 24px; border-radius: 50%; background: var(--fill-2); color: var(--ink); font-size: 12px; font-weight: 600; }
.name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.about { display: grid; padding: 8px; overflow-wrap: anywhere; }
.about small { color: var(--ink-2); }
.theme { display: flex; align-items: center; justify-content: space-between; gap: 16px; padding: 8px; margin-bottom: 4px; border-block: 1px solid var(--line); }
header p { padding: 8px; }
.small .top { flex-direction: column; gap: 8px; }
.small .brand { padding: 4px 0 0; }
.small .brand span, .small nav h2, .small nav span, .small .name, .small .account svg, .small .update { display: none; }
.small nav section + section { padding-top: 16px; border-top: 1px solid var(--line); }
main { width: 100%; padding: 20px 24px 48px; }
main:focus { outline: none; }

/* Without room for both, the panel covers the page. */
@media (max-width: 1100px) { #beside { position: fixed; right: 0; } }
@media (max-width: 860px) {
  #beside, #filters { position: fixed; z-index: 16; height: auto; }
  :is(#beside, #filters):not(:empty) { bottom: 0; }
  .shell, .shell.small { display: block; }
  header { height: auto; padding: 4px 12px; border-right: 0; border-bottom: 1px solid var(--line); background: var(--page); }
  .small .top { flex-direction: row; }
  .small .brand span, .small .name, .small nav span, .small .account svg { display: initial; }
  .small nav h2 { display: block; }
  .top { min-height: 44px; }
  .fold { display: none; }
  .open { display: grid; width: 44px; height: 44px; margin-right: -12px; }
  header > :not(.top) { display: none; }
  .opened header { height: 100dvh; padding-bottom: 12px; }
  .opened header > * { display: flex; }
  nav a { min-height: 44px; }
  main { padding: 16px 12px 48px; }
}
</style>
