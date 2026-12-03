<script setup lang="ts">
import { ref } from 'vue'
import { api, type Person } from '../api'
import { attempt, state } from '../state'
import Copy from '../ui/Copy.vue'
import Modal from '../ui/Modal.vue'

const people = ref<Person[]>()
const form = ref<{ email: string; role: Person['role'] }>()
const link = ref<{ email: string; url: string }>()
const disabling = ref<Person>()

const load = async () => {
  people.value = await api('people')
}
attempt(load)

const show = (email: string, path: string) => (link.value = { email, url: location.origin + path })
const add = () => attempt(async () => {
  const { email, role } = form.value!
  if (people.value!.some((p) => p.email === email.trim().toLowerCase())) throw new Error('That person is already here')
  show(email, (await api<{ link: string }>('people', 'POST', { email, role })).link)
  form.value = undefined
  await load()
})
const newLink = (p: Person) => attempt(async () => show(p.email, (await api<{ link: string }>(`people/${p.id}/link`, 'POST')).link))
const change = (p: Person, what: { role?: Person['role']; disabled?: boolean }) => attempt(async () => {
  try {
    await api(`people/${p.id}`, 'PUT', what)
    disabling.value = undefined
  } finally {
    await load()
  }
})
const status = (p: Person) => (p.disabled_at ? ['Disabled', 'bad'] : p.joined ? ['Active', 'good'] : ['Not joined yet', ''])
</script>

<template>
  <div class="head">
    <div>
      <h1>People</h1>
      <p>Administrators see and change everything. Users see their own keys and usage.</p>
    </div>
    <button class="button main" @click="form = { email: '', role: 'user' }">Add a person</button>
  </div>

  <div v-if="people" class="panel scroll">
    <table>
      <thead><tr><th>Person</th><th>Role</th><th>Status</th><th class="number">Keys</th><th /></tr></thead>
      <tbody>
        <tr v-for="p in people" :key="p.id">
          <td>{{ p.email }}</td>
          <td>
            <span v-if="p.id === state.me?.id">Administrator (you)</span>
            <select v-else :value="p.role" :aria-label="`Role of ${p.email}`" @change="change(p, { role: ($event.target as HTMLSelectElement).value as Person['role'] })">
              <option value="user">User</option>
              <option value="admin">Administrator</option>
            </select>
          </td>
          <td><span class="status" :class="status(p)[1]">{{ status(p)[0] }}</span></td>
          <td class="number">{{ p.keys }}</td>
          <td class="end">
            <template v-if="p.id !== state.me?.id">
              <button v-if="!p.disabled_at" class="link" @click="newLink(p)">{{ p.joined ? 'Reset password' : 'New link' }}</button>
              <button v-if="p.disabled_at" class="link" @click="change(p, { disabled: false })">Enable</button>
              <button v-else class="link" @click="disabling = p">Disable</button>
            </template>
          </td>
        </tr>
      </tbody>
    </table>
  </div>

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

  <Modal v-if="disabling" :title="`Disable ${disabling.email}?`" @close="disabling = undefined">
    <div class="form">
      <p>Their {{ disabling.keys }} {{ disabling.keys === 1 ? 'key stops' : 'keys stop' }} working at once. You can enable them again.</p>
      <div class="actions end">
        <button class="button" @click="disabling = undefined">Cancel</button>
        <button class="button danger" @click="change(disabling, { disabled: true })">Disable</button>
      </div>
    </div>
  </Modal>
</template>

<style scoped>
select { width: 160px; }
</style>
