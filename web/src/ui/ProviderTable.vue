<script setup lang="ts">
import { ref } from 'vue'
import { api, type Named, type Provider } from '../api'
import { label, lastMonth } from '../filters'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, notify } from '../state'
import Drawer from './Drawer.vue'
import Grid from './Grid.vue'

type Row = Provider & { usage?: Named }
const props = defineProps<{ plain?: boolean; tools?: boolean }>()
const emit = defineEmits<{ changed: [] }>()
const providers = ref<Row[]>()
const editing = ref<Provider | 'new'>()
const form = ref({ template: 'vllm', name: '', base_url: '', key: '', input: '', output: '', pass: false, own: false, client: '' })

async function load() {
  const [list, usage] = await Promise.all([api<Provider[]>('providers'), api<Named[]>(`usage?by=provider&${props.tools ? 'api=tools&' : ''}${lastMonth()}`)])
  providers.value = list.filter((p) => p.tools === !!props.tools).map((p) => ({ ...p, usage: usage.find((u) => u.name === p.name) }))
}
attempt(load)

const places: Record<string, string> = {
  vertex: 'https://aiplatform.googleapis.com/v1/projects/your-project/locations/global/endpoints/openapi',
  azure: 'https://your-resource.openai.azure.com/openai/v1', mcp: 'https://mcp.example.com/mcp',
}
/** People sign in to these themselves. */
const seat = (p: Provider) => ['sign-in', 'claude-login'].includes(p.auth)

function status(p: Provider): [string, string] {
  if (!p.enabled) return ['Off', '']
  if (p.problem) return ['Needs a key', '']
  if (p.failing) return ['Keeps failing', 'bad']
  // A server that answers always lists at least one model.
  if (p.models === 0 && !p.tools && p.auth !== 'claude-login') return ['No models found', 'warn']
  return ['Ready', 'good']
}

const all: Column<Row>[] = [
  { id: 'title', title: props.tools ? 'Server' : 'Provider', value: (p) => p.title, width: 260 },
  { id: 'status', title: 'Status', value: (p) => status(p)[0], width: 130, filter: true },
  { id: 'billing', title: 'Billing', value: (p) => label(p.billing), width: 120, filter: true },
  { id: 'models', title: 'Models', type: 'number', value: (p) => (p.problem ? 0 : p.models) || null, width: 90 },
  ...usageColumns<Row>((p) => p.usage, ['cost', 'requests', 'errors', 'slowest'], ' (30d)'),
  // The first order does not depend on the status, so a row stays where it is when its button is pressed.
  { id: 'order', title: '', value: (p) => `${+p.built_in}${+(p.billing === 'seat')}${p.title}`, hidden: true },
  { id: 'action', title: '', value: () => null, width: 90 },
]

const left = props.plain ? ['title', 'status', 'models', 'order', 'action'] : props.tools ? ['title', 'status', 'requests', 'errors', 'order', 'action'] : all.map((c) => c.id)
const columns = all.filter((c) => left.includes(c.id))
/** Where people come back to after signing in. */
const back = `${location.origin}/tools`
const what = props.tools ? 'Add an MCP server' : 'Add your own server'

function edit(p: Provider | 'new') {
  form.value = { template: props.tools ? 'mcp' : 'vllm', name: '', base_url: p === 'new' ? '' : p.base_url, key: '', input: '', output: '', pass: p !== 'new' && p.pass, own: false, client: '' }
  editing.value = p
}

async function save(name: string, settings: object, key?: string) {
  const saved = await attempt(() => api(`providers/${name}`, 'PUT', { settings, key }))
  if (!saved) return
  editing.value = undefined
  await attempt(load)
  // The model list takes a moment to arrive.
  setTimeout(load, 2000)
  emit('changed')
}

function submit() {
  const f = form.value
  const p = editing.value!
  if (p === 'new') {
    const settings: Record<string, unknown> = { template: f.template, title: f.name, base_url: f.base_url }
    if (f.input && f.output) settings.default_price = { input: Number(f.input), output: Number(f.output) }
    if (f.own) Object.assign(settings, { auth: 'sign-in', ...(f.client && { client_id: f.client }) })
    const name = f.name.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')
    if (providers.value?.some((x) => x.name === name)) return notify('That name is taken')
    return save(name, settings, f.key || undefined)
  }
  const settings = { ...(f.base_url !== p.base_url && { base_url: f.base_url }), ...(f.pass !== p.pass && { pass: f.pass }) }
  return save(p.name, settings, f.key || undefined)
}

defineExpose({ add: () => edit('new') })
const remove = (p: Provider) => attempt(async () => {
  await api(`providers/${p.name}`, 'DELETE')
  editing.value = undefined
  await load()
  emit('changed')
})
</script>

<template>
  <Grid :name="tools ? 'Servers' : 'Providers'" :columns="columns" :rows="providers" :id="(p) => p.name" sort="order" :plain="plain || tools" :current="typeof editing === 'object' ? editing.name : undefined" @refresh="attempt(load)">
    <template #cell-title="{ row }">{{ row.title }} <span v-if="!row.built_in" class="faint">{{ row.base_url }}</span></template>
    <template #cell-status="{ row }"><span class="status" :class="status(row)[1]">{{ status(row)[0] }}</span></template>
    <template #cell-action="{ row }">
      <button v-if="!row.enabled && !row.in_file" class="link" @click="save(row.name, { enabled: true })">Turn on</button>
      <button v-else class="link" @click="edit(row)">{{ row.problem ? 'Connect' : 'Edit' }}</button>
    </template>
  </Grid>

  <Drawer v-if="editing" :title="editing === 'new' ? what : editing.title" @close="editing = undefined">
    <form class="form" @submit.prevent="submit">
      <template v-if="editing === 'new'">
        <label v-if="!tools" class="field">
          <span>Server</span>
          <select v-model="form.template"><option value="vllm">vLLM</option><option value="sglang">SGLang</option><option value="azure">Azure OpenAI</option><option value="vertex">Google Vertex AI</option><option value="generic">Other, with an OpenAI-compatible API</option></select>
        </label>
        <label class="field"><span>Name</span><input v-model="form.name" :placeholder="tools ? 'GitHub' : 'GPU 1'" required /></label>
      </template>
      <p v-else-if="editing.in_file" class="quiet">This provider is set in meterhouse.toml. Change it there.</p>

      <label v-if="editing === 'new' || !editing.built_in" class="field">
        <span>Address</span>
        <input v-model="form.base_url" type="url" :placeholder="places[form.template] ?? 'http://gpu1:8000/v1'" required :disabled="editing !== 'new' && editing.in_file" />
      </label>
      <label v-if="editing === 'new' && tools" class="field">
        <span>Account</span>
        <select v-model="form.own"><option :value="false">One for everyone</option><option :value="true">Everyone signs in to their own</option></select>
      </label>
      <label v-if="editing === 'new' && form.own" class="field">
        <span>Client ID</span><input v-model="form.client" />
        <small>Only for servers that let in no app they don't know, such as GitHub. Register Meterhouse there, with the address {{ back }}</small>
      </label>
      <label v-if="editing === 'new' ? !form.own || form.client : !seat(editing)" class="field">
        <span>{{ form.own ? 'Client secret' : 'API key' }}</span>
        <input v-model="form.key" type="password" autocomplete="off" :disabled="editing !== 'new' && editing.key_in_file" :required="editing !== 'new' && !!editing.problem" :placeholder="editing !== 'new' && editing.has_key ? 'Saved. Type a new one to replace it' : ''" />
        <small v-if="editing === 'new' && form.template === 'vertex'">The whole JSON file of a service account</small>
        <small v-else-if="editing === 'new' && form.template !== 'azure' && !form.own">Only if your server asks for one</small>
        <small v-else-if="editing !== 'new' && editing.key_in_file">Set in secrets.env</small>
      </label>
      <label v-if="editing !== 'new' && !tools && !seat(editing)" class="check">
        <input v-model="form.pass" type="checkbox" :disabled="editing.in_file" />
        <span>Open its whole API, at /pass/{{ editing.name }}<small>Everyone with a key then shares this account and the files in it.</small></span>
      </label>
      <fieldset v-if="editing === 'new' && !tools">
        <legend>Cost per million tokens, in dollars</legend>
        <label class="field"><span>Input</span><input v-model="form.input" inputmode="decimal" placeholder="0.10" /></label>
        <label class="field"><span>Output</span><input v-model="form.output" inputmode="decimal" placeholder="0.40" /></label>
        <small class="quiet">Optional. Without it, usage counts as unpriced.</small>
      </fieldset>

      <div class="actions end">
        <template v-if="editing !== 'new' && !editing.in_file">
          <button v-if="!editing.built_in" type="button" class="button danger" @click="remove(editing)">Remove</button>
          <button type="button" class="button" @click="save(editing.name, { enabled: false })">Turn off</button>
        </template>
        <button v-if="editing === 'new' || !editing.built_in || !seat(editing)" class="button main">Save</button>
      </div>
    </form>
  </Drawer>
</template>

<style scoped>
fieldset { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; margin: 0; padding: 0; border: 0; }
legend { margin-bottom: 8px; padding: 0; font-weight: 500; }
fieldset small { grid-column: 1 / -1; }
</style>
