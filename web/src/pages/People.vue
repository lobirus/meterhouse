<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Named, type Person, type Team } from '../api'
import { label, lastMonth } from '../filters'
import { money, number } from '../format'
import type { Column } from '../grid'
import { tokens, usageColumns } from '../metrics'
import { attempt, is, notify, state } from '../state'
import Copy from '../ui/Copy.vue'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'
import Modal from '../ui/Modal.vue'

type Row = Person & { usage?: Named }
const people = ref<Row[]>()
const form = ref<{ email: string; role: Person['role']; team: string }>()
const teams = ref<string[]>([])
const admin = is('admin')
/** Managers look after the users of their own team. */
const manages = (p: Person) => p.id !== state.me?.id && (admin || (is('manager') && p.role === 'user'))
const roles: [Person['role'], string][] = [
  ['user', 'Sees their own keys and usage'], ['manager', 'Sees the usage of their team and can limit it'],
  ['viewer', 'Sees everything and changes nothing'], ['admin', 'Sees and changes everything'],
]
const link = ref<{ email: string; url: string; sent: boolean }>()
const openId = ref<number>()
const open = computed(() => people.value?.find((p) => p.id === openId.value))
const disabling = ref<Row[]>([])

const load = async () => {
  const [list, usage, all] = await Promise.all([api<Person[]>('people'), api<Named[]>(`usage?by=user&${lastMonth()}`), api<Team[]>('teams')])
  teams.value = all.map((t) => t.name)
  people.value = list.map((p) => ({ ...p, usage: usage.find((u) => u.name === p.email) }))
}
attempt(load)

const status = (p: Person) => (p.disabled_at ? 'Disabled' : p.joined ? 'Active' : 'Not joined yet')
const tone = (p: Person) => (p.disabled_at ? 'bad' : p.joined ? 'good' : '')
const columns: Column<Row>[] = [
  { id: 'email', title: 'Person', value: (p) => p.email, width: 215 },
  { id: 'role', title: 'Role', value: (p) => label(p.role), width: 110, filter: true },
  { id: 'team', title: 'Team', value: (p) => p.team, width: 110, filter: true },
  { id: 'status', title: 'Status', value: status, width: 130, filter: true },
  { id: 'keys', title: 'Keys', type: 'number', value: (p) => p.keys, width: 65, total: true },
  ...usageColumns<Row>((p) => p.usage, ['cost', 'seats', 'requests', 'last'], ' (30d)'),
  { id: 'created_at', title: 'Added', type: 'date', value: (p) => p.created_at, width: 135, hidden: true },
]

const show = (email: string, made: { link: string; sent: boolean }) => (link.value = { email, url: location.origin + made.link, sent: made.sent })
const add = () => attempt(async () => {
  const { email, role, team } = form.value!
  if (people.value!.some((p) => p.email === email.trim().toLowerCase())) throw new Error('That person is already here')
  show(email, await api('people', 'POST', { email, role, team }))
  form.value = undefined
  await load()
})
const newLink = (p: Person) => attempt(async () => {
  const made = await api<{ link: string; sent: boolean }>(`people/${p.id}/link`, 'POST')
  openId.value = undefined
  show(p.email, made)
})
/** Your own role stays as it is, so there is always an administrator left. */
const change = (list: Person[], what: { role?: Person['role']; disabled?: boolean; team?: string }) => attempt(async () => {
  const others = list.filter((p) => 'team' in what || p.id !== state.me!.id)
  disabling.value = []
  try {
    for (const p of others) await api(`people/${p.id}`, 'PUT', what)
    notify(`Changed ${others.length} ${others.length === 1 ? 'person' : 'people'}`)
  } finally {
    await load()
  }
})
</script>

<template>
  <div class="head">
    <h1>People</h1>
    <button v-if="is('admin', 'manager')" class="button main" @click="form = { email: '', role: 'user', team: '' }">Add a person</button>
  </div>

  <Grid name="People" :columns="columns" :rows="people" :id="(p) => p.id" sort="email" :selectable="admin" opens :current="openId" @open="openId = openId === $event.id ? undefined : $event.id" @refresh="attempt(load)">
    <template #selected="{ rows, clear }">
      <button class="button" @click="change(rows, { disabled: false }).then(clear)">Enable</button>
      <button class="button danger" @click="disabling = rows">Disable</button>
    </template>
    <template #cell-status="{ row }"><span class="status" :class="tone(row)">{{ status(row) }}</span></template>
    <template #cell-email="{ row }">{{ row.email }}<span v-if="row.id === state.me?.id" class="faint"> (you)</span></template>
  </Grid>

  <datalist id="teams"><option v-for="t in teams" :key="t">{{ t }}</option></datalist>
  <Drawer v-if="open" :title="open.email" @close="openId = undefined">
    <div class="form">
      <p class="status" :class="tone(open)">{{ status(open) }}</p>
      <label class="field"><span>Role</span>
        <select :value="open.role" :disabled="!admin || open.id === state.me?.id" @change="change([open], { role: ($event.target as HTMLSelectElement).value as Person['role'] })"><option v-for="[id] in roles" :key="id" :value="id">{{ label(id) }}</option></select>
        <small>{{ roles.find(([id]) => id === open!.role)![1] }}</small>
      </label>
      <label class="field"><span>Team</span>
        <input :value="open.team ?? ''" list="teams" placeholder="None" :disabled="!admin" @change="change([open], { team: ($event.target as HTMLInputElement).value })" />
      </label>
      <dl>
        <dt>Keys</dt><dd>{{ open.keys }}</dd>
        <dt>Requests in 30 days</dt><dd>{{ number(open.usage?.requests ?? 0) }}</dd>
        <dt>Tokens in 30 days</dt><dd>{{ number(open.usage ? tokens(open.usage) : 0) }}</dd>
        <dt>Cost in 30 days</dt><dd>{{ money(open.usage?.cost_nanousd ?? 0) }}</dd>
      </dl>
      <div class="actions">
        <RouterLink class="button" :to="{ path: '/requests', query: { user: open.email } }">Requests</RouterLink>
        <RouterLink class="button" :to="{ path: '/keys', query: { search: open.email } }">Keys</RouterLink>
        <template v-if="manages(open)">
          <button v-if="!open.disabled_at" class="button" @click="newLink(open)">{{ open.joined ? 'Reset password' : 'New joining link' }}</button>
          <button v-if="open.disabled_at" class="button" @click="change([open], { disabled: false })">Enable</button>
          <button v-else class="button danger" @click="disabling = [open]">Disable</button>
        </template>
      </div>
    </div>
  </Drawer>

  <Modal v-if="form" title="Add a person" @close="form = undefined">
    <form class="form" @submit.prevent="add">
      <label class="field"><span>Email</span><input v-model="form.email" type="email" required /></label>
      <label v-if="admin" class="field"><span>Role</span><select v-model="form.role"><option v-for="[id] in roles" :key="id" :value="id">{{ label(id) }}</option></select><small>{{ roles.find(([id]) => id === form!.role)![1] }}</small></label>
      <label v-if="admin" class="field"><span>Team</span><input v-model="form.team" list="teams" placeholder="Optional" /></label>
      <div class="actions end"><button class="button main">Add person</button></div>
    </form>
  </Modal>

  <Modal v-if="link" :title="link.sent ? 'Invitation sent' : 'Send this link'" @close="link = undefined">
    <div class="form">
      <p v-if="!state.passwords">{{ link.email }} can sign in here with their company account.</p>
      <p v-else-if="link.sent">{{ link.email }} got this link by email. It works once, for 7 days.</p>
      <p v-else>{{ link.email }} can choose a password with it. It works once, for 7 days.</p>
      <Copy :text="link.url" label="Copy link" />
    </div>
  </Modal>

  <Modal v-if="disabling.length" :title="disabling.length === 1 ? `Disable ${disabling[0]!.email}?` : `Disable ${disabling.length} people?`" @close="disabling = []">
    <div class="form">
      <p>Their keys stop working at once, and they are signed out. You can enable them again.</p>
      <div class="actions end">
        <button class="button" @click="disabling = []">Cancel</button>
        <button class="button danger" @click="change(disabling, { disabled: true })">Disable</button>
      </div>
    </div>
  </Modal>
</template>

<style scoped>
dl { display: grid; grid-template-columns: 170px 1fr; gap: 6px 16px; }
dt { color: var(--ink-2); }
</style>
