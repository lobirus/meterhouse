<script setup lang="ts">
import { ref } from 'vue'
import { api, safe, type Model, type Route } from '../api'
import type { Column } from '../grid'
import { attempt, notify, state } from '../state'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'

const admin = state.me?.role === 'admin'
const routes = ref<Route[]>()
const models = ref<string[]>([])
const editing = ref(false)
const form = ref({ name: '', targets: [''], old: '' })

const load = async () => {
  const [names, list] = await Promise.all([api<Route[]>('routes'), api<Model[]>('models')])
  routes.value = names
  models.value = list.map((m) => m.name)
}
attempt(load)

const columns: Column<Route>[] = [
  { id: 'name', title: 'Name', value: (r) => r.name, width: 180 },
  { id: 'targets', title: 'Models, in the order they are tried', value: (r) => r.targets.join(', then '), width: 420 },
  { id: 'source', title: 'Set in', value: (r) => (r.in_file ? 'meterhouse.toml' : 'Console'), width: 140, filter: true },
]

function edit(route?: Route) {
  if (route && !admin) return
  if (route?.in_file) return notify('This name is set in meterhouse.toml. Change it there')
  form.value = { name: route?.name ?? '', targets: [...(route?.targets ?? ['']), ...(route ? [''] : [])], old: route?.name ?? '' }
  editing.value = true
}
const save = () => attempt(async () => {
  const { name, targets, old } = form.value
  if (name !== old && routes.value!.some((r) => r.name === name)) throw new Error('That name is taken')
  await api(`routes/${safe(name)}`, 'PUT', targets.map((t) => t.trim()).filter(Boolean))
  if (old && old !== name) await api(`routes/${safe(old)}`, 'PUT', [])
  editing.value = false
  await load()
})
const remove = () => attempt(async () => {
  await api(`routes/${safe(form.value.old)}`, 'PUT', [])
  editing.value = false
  await load()
})
</script>

<template>
  <div class="head">
    <div>
      <h1>Model names</h1>
      <p>Point a name like <code>fast</code> at a model, and change the model later without touching your apps.</p>
    </div>
    <button v-if="admin" class="button main" @click="edit()">Add a name</button>
  </div>

  <Grid name="Model names" :columns="columns" :rows="routes" :id="(r) => r.name" sort="name" :opens="admin" :current="editing ? form.old : undefined" @open="edit" @refresh="attempt(load)">
    <template #cell-name="{ row }"><code>{{ row.name }}</code></template>
    <template #cell-targets="{ row }"><code>{{ row.targets.join(', then ') }}</code></template>
    <template #empty><h2>No names</h2><p>Apps can still ask for every model by its full name.</p></template>
  </Grid>

  <Drawer v-if="editing" :title="form.old ? `Edit ${form.old}` : 'Add a name'" @close="editing = false">
    <form class="form" @submit.prevent="save">
      <label class="field"><span>Name</span><input v-model="form.name" placeholder="fast" pattern="[^\/]+" title="Without a slash" required /></label>
      <div class="field">
        <span>Models to try, in order</span>
        <input v-for="(_, i) in form.targets" :key="i" v-model="form.targets[i]" list="models" :aria-label="`Model ${i + 1}`" :placeholder="i ? 'Used if the one above fails' : 'provider/model'" :required="!i" />
        <datalist id="models"><option v-for="m in models" :key="m">{{ m }}</option></datalist>
        <div><button type="button" class="link" @click="form.targets.push('')">Add another</button></div>
      </div>
      <div class="actions end">
        <button v-if="form.old" type="button" class="button danger" @click="remove">Remove</button>
        <button class="button main">Save</button>
      </div>
    </form>
  </Drawer>
</template>
