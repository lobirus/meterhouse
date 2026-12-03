<script setup lang="ts">
import { ref } from 'vue'
import { api, type Named, type Person, type Team } from '../api'
import { lastMonth } from '../filters'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, is } from '../state'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'

type Row = Team & { usage?: Named; members: Person[] }
const admin = is('admin')
const teams = ref<Row[]>()
const form = ref<{ id?: number; name: string; members: Person[] }>()

const load = async () => {
  const [list, usage, people] = await Promise.all([api<Team[]>('teams'), api<Named[]>(`usage?by=team&${lastMonth()}`), api<Person[]>('people')])
  teams.value = list.map((t) => ({ ...t, usage: usage.find((u) => u.name === t.name), members: people.filter((p) => p.team === t.name) }))
}
attempt(load)

const columns: Column<Row>[] = [
  { id: 'name', title: 'Team', value: (t) => t.name, width: 220 },
  { id: 'people', title: 'People', type: 'number', value: (t) => t.people, width: 90, total: true },
  { id: 'managers', title: 'Managers', value: (t) => t.members.filter((p) => p.role === 'manager').map((p) => p.email).join(', '), width: 220 },
  ...usageColumns<Row>((t) => t.usage, ['cost', 'seats', 'requests', 'last'], ' (30d)'),
]
const done = async () => {
  form.value = undefined
  await load()
}
const save = () => attempt(async () => {
  const { id, name } = form.value!
  await api(id ? `teams/${id}` : 'teams', id ? 'PUT' : 'POST', { name })
  await done()
})
const remove = () => attempt(async () => {
  await api(`teams/${form.value!.id}`, 'DELETE')
  await done()
})
</script>

<template>
  <div class="head">
    <div>
      <h1>Teams</h1>
      <p>People join a team under People. A manager sees the usage of their own team and can limit it.</p>
    </div>
    <button v-if="admin" class="button main" @click="form = { name: '', members: [] }">Add a team</button>
  </div>

  <Grid name="Teams" :columns="columns" :rows="teams" :id="(t) => t.id" sort="name" opens :current="form?.id" @open="form = form?.id === $event.id ? undefined : { ...$event }" @refresh="attempt(load)">
    <template #empty><h2>No teams</h2><p>Teams show what each part of your company uses, and can have budgets.</p></template>
  </Grid>

  <Drawer v-if="form" :title="form.id ? form.name : 'Add a team'" @close="form = undefined">
    <form class="form" @submit.prevent="save">
      <label class="field"><span>Name</span><input v-model="form.name" required :disabled="!admin" /></label>
      <div v-if="form.id" class="actions">
        <RouterLink class="button" :to="{ path: '/', query: { team: form.name } }">Usage</RouterLink>
        <RouterLink class="button" :to="{ path: '/people', query: { team: form.name } }">People</RouterLink>
      </div>
      <div v-if="admin" class="actions end">
        <button v-if="form.id" type="button" class="button danger" title="People stay, without a team" @click="remove">Remove</button>
        <button class="button main">Save</button>
      </div>
    </form>
  </Drawer>
</template>
