<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Named, type Prompt } from '../api'
import { lastMonth } from '../filters'
import { dateTime } from '../format'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, is, notify } from '../state'
import Copy from '../ui/Copy.vue'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'

type Row = Prompt & { usage?: Named }
const all = ref<Prompt[]>([])
const rows = ref<Row[]>()
const form = ref<{ name: string; text: string; isNew: boolean; version?: number }>()
const edits = is('admin', 'manager')

async function load() {
  const [list, tags] = await Promise.all([api<Prompt[]>('prompts'), api<Named[]>(`usage?by=tag&${lastMonth()}`)])
  all.value = list
  // The newest version of each comes first.
  rows.value = list.filter((p, i) => p.name !== list[i - 1]?.name).map((p) => ({ ...p, usage: tags.find((t) => t.name === `prompt:${p.name}@${p.version}`) }))
}
attempt(load)

const columns: Column<Row>[] = [
  { id: 'name', title: 'Prompt', value: (p) => p.name, width: 200 },
  { id: 'version', title: 'Version', type: 'number', value: (p) => p.version, width: 90 },
  { id: 'text', title: 'Text', value: (p) => p.text, width: 340 },
  { id: 'at', title: 'Changed', type: 'date', value: (p) => p.at, width: 170 },
  { id: 'who', title: 'By', value: (p) => p.who, width: 180, filter: true },
  ...usageColumns<Row>((p) => p.usage, ['requests', 'cost'], ' (30d)'),
]
const versions = computed(() => all.value.filter((p) => p.name === form.value?.name))
const variables = computed(() => [...new Set([...(form.value?.text ?? '').matchAll(/\{\{\s*([\w.-]+)\s*\}\}/g)].map((m) => m[1]!))])
const example = computed(() => `"prompt": ${JSON.stringify({ id: form.value!.name || 'name', ...(variables.value.length && { variables: Object.fromEntries(variables.value.map((v) => [v, '…'])) }) }, null, 2)}`)

const open = (p: Prompt) => (form.value = { name: p.name, text: p.text, isNew: false, version: p.version })
const save = () => attempt(async () => {
  const { name, text, isNew } = form.value!
  if (isNew && all.value.some((p) => p.name === name.trim())) throw new Error('That name is taken')
  const { version } = await api<{ version: number }>(`prompts/${encodeURIComponent(name.trim())}`, 'PUT', { text })
  notify(`Saved as version ${version}`)
  form.value = undefined
  await load()
})
const remove = () => attempt(async () => {
  await api(`prompts/${encodeURIComponent(form.value!.name)}`, 'DELETE')
  form.value = undefined
  await load()
})
</script>

<template>
  <div class="head">
    <div>
      <h1>Prompts</h1>
      <p>Instructions that apps use by name. Change one here, and every app has it at once.</p>
    </div>
    <button v-if="edits" class="button main" @click="form = { name: '', text: '', isNew: true }">Add a prompt</button>
  </div>
  <Grid name="Prompts" :columns="columns" :rows="rows" :id="(p) => p.name" sort="name" opens :current="form?.name" @open="open" @refresh="attempt(load)">
    <template #empty><h2>No prompts</h2><p>Nothing is saved yet, or nothing matches these filters.</p></template>
  </Grid>

  <Drawer v-if="form" :key="form.isNew ? '' : form.name" :title="form.isNew ? 'Add a prompt' : form.name" @close="form = undefined">
    <form class="form" @submit.prevent="save">
      <label v-if="form.isNew" class="field"><span>Name</span><input v-model="form.name" placeholder="support-reply" pattern="[A-Za-z0-9_.\-]+" required /></label>
      <label class="field"><span>Text</span><textarea v-model="form.text" rows="12" :readonly="!edits" required /><small>Apps fill in variables, such as <code v-pre>{{customer}}</code>.</small></label>
      <div class="actions end">
        <template v-if="!form.isNew">
          <button v-if="edits" type="button" class="button danger" @click="remove">Remove</button>
          <RouterLink class="button" :to="{ path: '/try', query: { prompt: form.name } }">Try it</RouterLink>
        </template>
        <button v-if="edits" class="button main">Save</button>
      </div>
      <div><h3>In a request</h3><Copy :text="example" /></div>
      <div v-if="versions.length > 1">
        <h3>Versions</h3>
        <ul><li v-for="v in versions" :key="v.version">
          <button type="button" class="item" :aria-current="v.version === form.version" @click="form.text = v.text; form.version = v.version">Version {{ v.version }}<small>{{ v.who }}, {{ dateTime(v.at) }}</small></button>
        </li></ul>
      </div>
    </form>
  </Drawer>
</template>

<style scoped>
h3 + * { margin-top: 8px; }
[aria-current='true'] { background: var(--accent-wash); }
</style>
