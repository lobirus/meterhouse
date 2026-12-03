<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Named, type Person } from '../api'
import { label, lastMonth } from '../filters'
import { money, number } from '../format'
import type { Column } from '../grid'
import { tokens, usageColumns } from '../metrics'
import { attempt, notify, state } from '../state'
import Copy from '../ui/Copy.vue'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'
import Modal from '../ui/Modal.vue'

type Row = Person & { usage?: Named }
const people = ref<Row[]>()
const form = ref<{ email: string; role: Person['role'] }>()
const link = ref<{ email: string; url: string }>()
const openId = ref<number>()
const open = computed(() => people.value?.find((p) => p.id === openId.value))
const disabling = ref<Row[]>([])

const load = async () => {
  const [list, usage] = await Promise.all([api<Person[]>('people'), api<Named[]>(`usage?by=user&${lastMonth()}`)])
  people.value = list.map((p) => ({ ...p, usage: usage.find((u) => u.name === p.email) }))
}
attempt(load)

const status = (p: Person) => (p.disabled_at ? 'Disabled' : p.joined ? 'Active' : 'Not joined yet')
const tone = (p: Person) => (p.disabled_at ? 'bad' : p.joined ? 'good' : '')
const columns: Column<Row>[] = [
  { id: 'email', title: 'Person', value: (p) => p.email, width: 240 },
  { id: 'role', title: 'Role', value: (p) => label(p.role), width: 120, filter: true },
  { id: 'status', title: 'Status', value: status, width: 130, filter: true },
  { id: 'keys', title: 'Keys', type: 'number', value: (p) => p.keys, width: 75, total: true },
  ...usageColumns<Row>((p) => p.usage, ['cost', 'seats', 'requests', 'last'], ' (30d)'),
  { id: 'created_at', title: 'Added', type: 'date', value: (p) => p.created_at, width: 170, hidden: true },
]

const show = (email: string, path: string) => (link.value = { email, url: location.origin + path })
const add = () => attempt(async () => {
  const { email, role } = form.value!
  if (people.value!.some((p) => p.email === email.trim().toLowerCase())) throw new Error('That person is already here')
  show(email, (await api<{ link: string }>('people', 'POST', { email, role })).link)
  form.value = undefined
  await load()
})
const newLink = (p: Person) => attempt(async () => {
  const { link } = await api<{ link: string }>(`people/${p.id}/link`, 'POST')
  openId.value = undefined
  show(p.email, link)
})
/** Changes everyone but you, so there is always an administrator left. */
const change = (list: Person[], what: { role?: Person['role']; disabled?: boolean }) => attempt(async () => {
  const others = list.filter((p) => p.id !== state.me!.id)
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
    <button class="button main" @click="form = { email: '', role: 'user' }">Add a person</button>
  </div>

  <Grid name="People" :columns="columns" :rows="people" :id="(p) => p.id" sort="email" selectable opens :current="openId" @open="openId = openId === $event.id ? undefined : $event.id" @refresh="attempt(load)">
    <template #selected="{ rows, clear }">
      <button class="button" @click="change(rows, { disabled: false }).then(clear)">Enable</button>
      <button class="button danger" @click="disabling = rows">Disable</button>
    </template>
    <template #cell-status="{ row }"><span class="status" :class="tone(row)">{{ status(row) }}</span></template>
    <template #cell-email="{ row }">{{ row.email }}<span v-if="row.id === state.me?.id" class="faint"> (you)</span></template>
  </Grid>

  <Drawer v-if="open" :title="open.email" @close="openId = undefined">
    <div class="form">
      <p class="status" :class="tone(open)">{{ status(open) }}</p>
      <label class="field"><span>Role</span>
        <select :value="open.role" :disabled="open.id === state.me?.id" @change="change([open], { role: ($event.target as HTMLSelectElement).value as Person['role'] })"><option value="user">User</option><option value="admin">Administrator</option></select>
        <small>Administrators see and change everything. Users see their own keys and usage.</small>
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
        <template v-if="open.id !== state.me?.id">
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
      <label class="field"><span>Role</span><select v-model="form.role"><option value="user">User</option><option value="admin">Administrator</option></select></label>
      <div class="actions end"><button class="button main">Add person</button></div>
    </form>
  </Modal>

  <Modal v-if="link" title="Send this link" @close="link = undefined">
    <div class="form">
      <p>{{ link.email }} can choose a password with it. It works once, for 7 days.</p>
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
