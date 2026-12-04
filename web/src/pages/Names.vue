<script setup lang="ts">
import { ref } from 'vue'
import { api, safe, type Model, type Route, type When } from '../api'
import type { Column } from '../grid'
import { attempt, is, notify } from '../state'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'

const admin = is('admin')
const routes = ref<Route[]>()
const models = ref<string[]>([])
const editing = ref(false)
const picks: Record<Route['pick'], string> = {
  order: 'The first one that works', balance: 'Spread requests between them', fastest: 'The fastest one lately', cheapest: 'The cheapest one',
}
const whens: Record<When, string> = {
  any: 'Any request', short: 'Short questions', long: 'Long requests', pictures: 'Pictures', tools: 'Requests with tools', thinking: 'Hard thinking',
}
const form = ref({ name: '', targets: [{ model: '', weight: 1, when: 'any' as When }], pick: 'order' as Route['pick'], timeout: '' as number | '', old: '' })

const load = async () => {
  const [names, list] = await Promise.all([api<Route[]>('routes'), api<Model[]>('models')])
  routes.value = names
  models.value = list.map((m) => m.name)
}
attempt(load)

const columns: Column<Route>[] = [
  { id: 'name', title: 'Name', value: (r) => r.name, width: 180 },
  { id: 'targets', title: 'Models', value: (r) => r.targets.map((t, i) => (r.when?.[i] && r.when[i] !== 'any' ? `${t} (${whens[r.when[i]].toLowerCase()})` : t)).join(', '), width: 420 },
  { id: 'pick', title: 'Which one answers', value: (r) => (r.targets.length > 1 ? picks[r.pick] : null), width: 220 },
  { id: 'source', title: 'Set in', value: (r) => (r.in_file ? 'meterhouse.toml' : 'Console'), width: 140, filter: true },
]

function edit(route?: Route) {
  if (route && !admin) return
  if (route?.in_file) return notify('This name is set in meterhouse.toml. Change it there')
  const targets = [...(route?.targets ?? []), ''].map((model, i) => ({ model, weight: route?.weights[i] ?? 1, when: route?.when?.[i] ?? 'any' }))
  form.value = { name: route?.name ?? '', targets, pick: route?.pick ?? 'order', timeout: route?.timeout ?? '', old: route?.name ?? '' }
  editing.value = true
}
const save = () => attempt(async () => {
  const { name, pick, timeout, old } = form.value
  const targets = form.value.targets.map((t) => ({ ...t, model: t.model.trim() })).filter((t) => t.model)
  if (name !== old && routes.value!.some((r) => r.name === name)) throw new Error('That name is taken')
  await api(`routes/${safe(name)}`, 'PUT', {
    targets: targets.map((t) => t.model), weights: pick === 'balance' ? targets.map((t) => t.weight) : [], pick,
    when: targets.some((t) => t.when !== 'any') ? targets.map((t) => t.when) : [], timeout: timeout || null,
  })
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
    <template #empty><h2>No names</h2><p>Apps can still ask for every model by its full name.</p></template>
  </Grid>

  <Drawer v-if="editing" :title="form.old ? `Edit ${form.old}` : 'Add a name'" @close="editing = false">
    <form class="form" @submit.prevent="save">
      <label class="field"><span>Name</span><input v-model="form.name" placeholder="fast" pattern="[^\/]+" title="Without a slash" required /></label>
      <div class="field">
        <span>Models</span>
        <div v-for="(t, i) in form.targets" :key="i" class="row">
          <input v-model="t.model" list="models" :aria-label="`Model ${i + 1}`" :placeholder="i ? 'Used if the one above fails' : 'provider/model'" :required="!i" />
          <input v-if="form.pick === 'balance'" v-model.number="t.weight" class="weight" type="number" min="0" :aria-label="`Share of model ${i + 1}`" title="Share of the requests" />
          <select v-if="t.model && form.targets.filter((x) => x.model).length > 1" v-model="t.when" :aria-label="`What model ${i + 1} goes first for`" title="What it goes first for"><option v-for="(title, id) in whens" :key="id" :value="id">{{ title }}</option></select>
        </div>
        <small v-if="form.targets.filter((x) => x.model).length > 1">A model can go first for some requests, such as those with pictures. The others are tried after it.</small>
        <datalist id="models"><option v-for="m in models" :key="m">{{ m }}</option></datalist>
        <div><button type="button" class="link" @click="form.targets.push({ model: '', weight: 1, when: 'any' })">Add another</button></div>
      </div>
      <label class="field"><span>Which one answers</span><select v-model="form.pick"><option v-for="(title, id) in picks" :key="id" :value="id">{{ title }}</option></select><small>If it fails, the next one is tried. One that keeps failing rests for 30 seconds.</small></label>
      <label class="field"><span>Give up waiting after (seconds)</span><input v-model.number="form.timeout" type="number" min="1" placeholder="Never" /><small>Then the next model is tried.</small></label>
      <div class="actions end">
        <button v-if="form.old" type="button" class="button danger" @click="remove">Remove</button>
        <button class="button main">Save</button>
      </div>
    </form>
  </Drawer>
</template>

<style scoped>
.row { display: flex; flex-wrap: wrap; gap: 8px; }
.row input:first-child { flex: 4 1 200px; }
.row select { flex: 1 0 145px; width: 145px; }
.row .weight { width: 70px; flex: none; }
</style>
