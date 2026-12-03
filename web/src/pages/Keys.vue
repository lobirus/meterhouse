<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Key, type Person } from '../api'
import { ago } from '../format'
import { attempt, state } from '../state'
import Connect from '../ui/Connect.vue'
import Modal from '../ui/Modal.vue'

const admin = state.me?.role === 'admin'
const keys = ref<Key[]>()
const people = ref<Person[]>([])
const creating = ref(false)
const form = ref({ email: '', project: '' })
const secret = ref('')
const revoking = ref<Key>()

const load = async () => {
  keys.value = await api('keys')
  if (admin) people.value = await api('people')
}
attempt(load)

const active = computed(() => keys.value?.filter((k) => !k.revoked_at).reverse())
const projects = computed(() => [...new Set(keys.value?.map((k) => k.project).filter(Boolean))])

function start() {
  form.value = { email: state.me!.email, project: '' }
  secret.value = ''
  creating.value = true
}
const create = () => attempt(async () => {
  secret.value = (await api<{ key: string }>('keys', 'POST', form.value)).key
  await load()
})
const revoke = () => attempt(async () => {
  await api(`keys/${revoking.value!.prefix}`, 'DELETE')
  revoking.value = undefined
  await load()
})
</script>

<template>
  <div class="head">
    <div>
      <h1>Keys</h1>
      <p>One key per app makes it easy to see what each one uses, and to switch one off.</p>
    </div>
    <button class="button main" @click="start">Create a key</button>
  </div>

  <div v-if="active" class="panel scroll">
    <table v-if="active.length">
      <thead><tr><th>Key</th><th v-if="admin">Person</th><th>Project</th><th>Created</th><th>Last used</th><th /></tr></thead>
      <tbody>
        <tr v-for="k in active" :key="k.prefix">
          <td><code>{{ k.prefix }}…</code></td>
          <td v-if="admin">{{ k.email }}</td>
          <td>{{ k.project ?? '–' }}</td>
          <td>{{ ago(k.created_at) }}</td>
          <td>{{ ago(k.last_used_at) }}</td>
          <td class="end"><button class="link" @click="revoking = k">Revoke</button></td>
        </tr>
      </tbody>
    </table>
    <div v-else class="empty">
      <h2>No keys yet</h2>
      <p>Your apps need one to use Meterhouse.</p>
    </div>
  </div>

  <Modal v-if="creating" :title="secret ? 'Your key is ready' : 'Create a key'" @close="creating = false">
    <Connect v-if="secret" :secret="secret" />
    <form v-else class="form" @submit.prevent="create">
      <label v-if="admin" class="field">
        <span>For</span>
        <select v-model="form.email"><option v-for="p in people" :key="p.id">{{ p.email }}</option></select>
      </label>
      <label class="field">
        <span>Project</span>
        <input v-model="form.project" list="projects" placeholder="Website" />
        <small>Optional. Groups the cost of several keys.</small>
        <datalist id="projects"><option v-for="p in projects" :key="p!">{{ p }}</option></datalist>
      </label>
      <div class="actions end"><button class="button main">Create key</button></div>
    </form>
  </Modal>

  <Modal v-if="revoking" title="Revoke this key?" @close="revoking = undefined">
    <div class="form">
      <p>Apps that use <code>{{ revoking.prefix }}…</code> stop working at once. This cannot be undone.</p>
      <div class="actions end">
        <button class="button" @click="revoking = undefined">Keep it</button>
        <button class="button danger" @click="revoke">Revoke key</button>
      </div>
    </div>
  </Modal>
</template>
