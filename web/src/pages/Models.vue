<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, safe, type Route } from '../api'
import { attempt, notify, state } from '../state'
import Modal from '../ui/Modal.vue'

const admin = state.me?.role === 'admin'
const routes = ref<Route[]>([])
const models = ref<string[]>([])
const search = ref('')
const editing = ref(false)
const form = ref({ name: '', targets: [''], old: '' })

const load = async () => {
  ;[routes.value, models.value] = await Promise.all([api<Route[]>('routes'), api<string[]>('models')])
}
attempt(load)

const own = computed(() => models.value.filter((m) => !routes.value.some((r) => r.name === m)))
const found = computed(() => own.value.filter((m) => m.toLowerCase().includes(search.value.trim().toLowerCase())))

function edit(route?: Route) {
  form.value = { name: route?.name ?? '', targets: [...(route?.targets ?? ['']), ...(route ? [''] : [])], old: route?.name ?? '' }
  editing.value = true
}

const save = () => attempt(async () => {
  const { name, targets, old } = form.value
  if (name !== old && routes.value.some((r) => r.name === name)) throw new Error('That name is taken')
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
const copy = (name: string) => navigator.clipboard?.writeText(name).then(() => notify(`Copied ${name}`))
</script>

<template>
  <div class="head">
    <div>
      <h1>Models</h1>
      <p>Apps can ask for any of these names.</p>
    </div>
    <button v-if="admin" class="button main" @click="edit()">Add a name</button>
  </div>

  <section>
    <h2>Your own names</h2>
    <p class="quiet">Point a name like <code>fast</code> at a model, and change the model later without touching your apps.</p>
    <div v-if="routes.length" class="panel scroll">
      <table>
        <thead><tr><th>Name</th><th>Tries in order</th><th /></tr></thead>
        <tbody>
          <tr v-for="r in routes" :key="r.name">
            <td><code>{{ r.name }}</code></td>
            <td><code>{{ r.targets.join(', then ') }}</code></td>
            <td class="end"><span v-if="r.in_file" class="quiet small">Set in meterhouse.toml</span><button v-else-if="admin" class="link" @click="edit(r)">Edit</button></td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>

  <section class="section">
    <h2>All models</h2>
    <div class="filters"><input v-model="search" type="search" :placeholder="`Search ${own.length} models`" aria-label="Search models" /></div>
    <ul v-if="found.length" class="panel models">
      <li v-for="m in found.slice(0, 200)" :key="m"><button title="Copy" @click="copy(m)">{{ m }}</button></li>
    </ul>
    <div v-else class="panel empty">{{ own.length ? 'No model has that in its name.' : 'No provider is connected yet.' }}</div>
    <p v-if="found.length > 200" class="quiet small">Search to see the other {{ found.length - 200 }}.</p>
  </section>

  <Modal v-if="editing" :title="form.old ? `Edit ${form.old}` : 'Add a name'" @close="editing = false">
    <form class="form" @submit.prevent="save">
      <label class="field"><span>Name</span><input v-model="form.name" placeholder="fast" pattern="[^\/]+" title="Without a slash" required /></label>
      <div class="field">
        <span>Models to try, in order</span>
        <input v-for="(_, i) in form.targets" :key="i" v-model="form.targets[i]" list="models" :aria-label="`Model ${i + 1}`" :placeholder="i ? 'Used if the one above fails' : 'provider/model'" :required="!i" />
        <datalist id="models"><option v-for="m in own" :key="m">{{ m }}</option></datalist>
        <div><button type="button" class="link" @click="form.targets.push('')">Add another</button></div>
      </div>
      <div class="actions end">
        <button v-if="form.old" type="button" class="button danger" @click="remove">Remove</button>
        <button class="button main">Save</button>
      </div>
    </form>
  </Modal>
</template>

<style scoped>
section > p { margin: 2px 0 12px; }
.models { columns: 320px; column-gap: 0; padding: 8px; }
.models button { width: 100%; padding: 6px 10px; border: 0; border-radius: 6px; background: none; font: 13px/1.5 var(--mono); text-align: left; overflow-wrap: anywhere; cursor: pointer; }
.models button:hover { background: var(--sunken); }
</style>
