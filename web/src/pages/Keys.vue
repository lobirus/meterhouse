<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Key, type Named, type Person } from '../api'
import { lastMonth } from '../filters'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, is, notify, state } from '../state'
import Connect from '../ui/Connect.vue'
import Grid from '../ui/Grid.vue'
import Modal from '../ui/Modal.vue'

type Row = Key & { usage?: Named }
const wide = !is('user')
const others = is('admin', 'manager')
const keys = ref<Row[]>()
const people = ref<Person[]>([])
const creating = ref(false)
interface Form { prefix?: string; email: string; title: string; project: string; expires: string; manages: boolean }
const form = ref<Form>({ email: '', title: '', project: '', expires: '', manages: false })
const secret = ref('')
const revoking = ref<Row[]>([])
const still = computed(() => revoking.value.filter((k) => !k.revoked_at))

const load = async () => {
  const [list, usage] = await Promise.all([api<Key[]>('keys'), api<Named[]>(`usage?by=key&${lastMonth()}`)])
  keys.value = list.map((k) => ({ ...k, usage: usage.find((u) => u.name === k.prefix) }))
  if (others) people.value = await api('people')
}
attempt(load)
const projects = computed(() => [...new Set(keys.value?.map((k) => k.project).filter(Boolean))])

const status = (k: Row) => (k.revoked_at ? 'Revoked' : k.expires_at && new Date(k.expires_at) < new Date() ? 'Expired' : 'Active')
const columns: Column<Row>[] = [
  { id: 'prefix', title: 'Key', value: (k) => k.prefix, width: 110 },
  { id: 'title', title: 'Name', value: (k) => k.title, width: 125 },
  { id: 'email', title: 'Person', value: (k) => k.email, width: 210, filter: wide, hidden: !wide },
  { id: 'project', title: 'Project', value: (k) => k.project, width: 140, filter: true },
  { id: 'status', title: 'Status', value: status, width: 100, filter: true },
  ...usageColumns<Row>((k) => k.usage, ['cost', 'requests'], ' (30d)').filter((c) => c.id !== 'last'),
  { id: 'last_used_at', title: 'Last used', type: 'date', value: (k) => k.last_used_at, width: 135 },
  { id: 'created_at', title: 'Created', type: 'date', value: (k) => k.created_at, width: 135, hidden: true },
  { id: 'expires_at', title: 'Expires', type: 'date', value: (k) => k.expires_at, width: 135, hidden: true },
  { id: 'manages', title: 'Manages Meterhouse', value: (k) => (k.manages ? 'Yes' : 'No'), width: 170, filter: true, hidden: true },
  { id: 'revoked_at', title: 'Revoked', type: 'date', value: (k) => k.revoked_at, width: 135, hidden: true },
]

function start() {
  form.value = { email: state.me!.email, title: '', project: '', expires: '', manages: false }
  secret.value = ''
  creating.value = true
}
/** The last moment of a day here. */
const body = () => ({ ...form.value, expires_at: form.value.expires ? new Date(`${form.value.expires}T23:59:59`) : null })
function edit(k: Row) {
  if (k.revoked_at || is('viewer')) return
  form.value = { prefix: k.prefix, email: k.email, title: k.title ?? '', project: k.project ?? '', expires: k.expires_at ? new Date(k.expires_at).toLocaleDateString('sv') : '', manages: k.manages }
  secret.value = ''
  creating.value = true
}
const create = () => attempt(async () => {
  if (form.value.prefix) {
    await api(`keys/${form.value.prefix}`, 'PUT', body())
    creating.value = false
  } else secret.value = (await api<{ key: string }>('keys', 'POST', body())).key
  await load()
})
const revoke = () => attempt(async () => {
  const list = still.value
  revoking.value = []
  try {
    for (const k of list) await api(`keys/${k.prefix}`, 'DELETE')
    notify(`Revoked ${list.length} ${list.length === 1 ? 'key' : 'keys'}`)
  } finally {
    await load()
  }
})
</script>

<template>
  <div class="head">
    <h1>Keys</h1>
    <button class="button main" @click="start">Create a key</button>
  </div>

  <Grid name="Keys" :columns="columns" :rows="keys" :id="(k) => k.prefix" sort="-created_at" 
    :selectable="!is('viewer')" :opens="!is('viewer')" @open="edit" @refresh="attempt(load)">
    <template #selected="{ rows }"><button class="button danger" @click="revoking = rows">Revoke</button></template>
    <template #cell-prefix="{ row }"><code>{{ row.prefix }}…</code></template>
    <template #cell-status="{ row }"><span class="status" :class="status(row) === 'Active' ? 'good' : ''">{{ status(row) }}</span></template>
    <template #cell-requests="{ row }"><RouterLink :to="{ path: '/requests', query: { key: row.prefix } }">{{ (row.usage?.requests ?? 0).toLocaleString('en-US') }}</RouterLink></template>
    <template #empty><h2>No keys</h2><p>Your apps need one to use Meterhouse. One key per app shows what each one uses.</p></template>
  </Grid>

  <Modal v-if="creating" :title="secret ? 'Your key is ready' : form.prefix ? `Key ${form.prefix}…` : 'Create a key'" @close="creating = false">
    <Connect v-if="secret" :secret="secret" />
    <form v-else class="form" @submit.prevent="create">
      <label v-if="others && !form.prefix" class="field">
        <span>For</span>
        <select v-model="form.email"><option v-for="p in people" :key="p.id">{{ p.email }}</option></select>
      </label>
      <label class="field"><span>Name</span><input v-model="form.title" placeholder="My laptop" /></label>
      <label class="field">
        <span>Project</span>
        <input v-model="form.project" list="projects" placeholder="Website" />
        <small>Optional. Groups the cost of several keys.</small>
        <datalist id="projects"><option v-for="p in projects" :key="p!">{{ p }}</option></datalist>
      </label>
      <label class="field"><span>Works until</span><input v-model="form.expires" type="date" /><small>Optional</small></label>
      <label><input v-model="form.manages" type="checkbox" /> Can also manage Meterhouse through its API, as {{ form.email }}</label>
      <div class="actions end"><button class="button main">{{ form.prefix ? 'Save' : 'Create key' }}</button></div>
    </form>
  </Modal>

  <Modal v-if="revoking.length" :title="still.length === 1 ? 'Revoke this key?' : `Revoke ${still.length} keys?`" @close="revoking = []">
    <div class="form">
      <p>Apps that use {{ still.length === 1 ? 'it' : 'them' }} stop working at once. This cannot be undone.</p>
      <div class="actions end">
        <button class="button" @click="revoking = []">Cancel</button>
        <button class="button danger" :disabled="!still.length" @click="revoke">Revoke</button>
      </div>
    </div>
  </Modal>
</template>
