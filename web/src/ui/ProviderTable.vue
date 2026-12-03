<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Provider } from '../api'
import { attempt, notify } from '../state'
import Modal from './Modal.vue'

const providers = ref<Provider[]>([])
const editing = ref<Provider | 'new'>()
const form = ref({ template: 'vllm', name: '', base_url: '', key: '', input: '', output: '' })

async function load() {
  providers.value = await api('providers')
}
attempt(load)

// The order does not depend on the status, so a row stays where it is when its button is pressed.
const sorted = computed(() => [...providers.value].sort((a, b) =>
  Number(a.built_in) - Number(b.built_in) || Number(a.billing === 'seat') - Number(b.billing === 'seat') || a.title.localeCompare(b.title)))

function status(p: Provider): [string, string] {
  if (!p.enabled) return ['Off', '']
  if (p.problem) return ['Needs a key', '']
  // A server that answers always lists at least one model.
  if (!p.models && p.auth !== 'claude-login') return ['No models found', 'warn']
  return ['Ready', 'good']
}

function edit(p: Provider | 'new') {
  form.value = { template: 'vllm', name: '', base_url: p === 'new' ? '' : p.base_url, key: '', input: '', output: '' }
  editing.value = p
}

async function save(name: string, settings: object, key?: string) {
  const saved = await attempt(() => api(`providers/${name}`, 'PUT', { settings, key }))
  if (!saved) return
  editing.value = undefined
  await attempt(load)
  // The model list takes a moment to arrive.
  setTimeout(load, 2000)
}

function submit() {
  const f = form.value
  const p = editing.value!
  if (p === 'new') {
    const settings: Record<string, unknown> = { template: f.template, title: f.name, base_url: f.base_url }
    if (f.input && f.output) settings.default_price = { input: Number(f.input), output: Number(f.output) }
    const name = f.name.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')
    if (providers.value.some((x) => x.name === name)) return notify('That name is taken')
    return save(name, settings, f.key || undefined)
  }
  const settings = !p.built_in && !p.in_file && f.base_url !== p.base_url ? { base_url: f.base_url } : {}
  return save(p.name, settings, f.key || undefined)
}

const remove = (p: Provider) => attempt(async () => {
  await api(`providers/${p.name}`, 'DELETE')
  editing.value = undefined
  await load()
})
</script>

<template>
  <div class="panel">
    <div class="scroll"><table>
      <thead><tr><th>Provider</th><th>Status</th><th class="number">Models</th><th><span class="sr">Actions</span></th></tr></thead>
      <tbody>
        <tr v-for="p in sorted" :key="p.name">
          <td>{{ p.title }}<small>{{ p.billing === 'seat' ? 'People use their own subscription' : p.built_in ? p.name : p.base_url }}</small></td>
          <td><span class="status" :class="status(p)[1]">{{ status(p)[0] }}</span></td>
          <td class="number">{{ (!p.problem && p.models) || '' }}</td>
          <td class="end">
            <button v-if="!p.enabled && !p.in_file" class="button" @click="save(p.name, { enabled: true })">Turn on</button>
            <button v-else class="button" @click="edit(p)">{{ p.problem ? 'Connect' : 'Edit' }}</button>
          </td>
        </tr>
      </tbody>
    </table></div>
    <div class="own">
      <p>Running vLLM, SGLang or another model server yourself?</p>
      <button class="button" @click="edit('new')">Add your own server</button>
    </div>
  </div>

  <Modal v-if="editing" :title="editing === 'new' ? 'Add your own server' : editing.title" @close="editing = undefined">
    <form class="form" @submit.prevent="submit">
      <template v-if="editing === 'new'">
        <label class="field">
          <span>Server</span>
          <select v-model="form.template"><option value="vllm">vLLM</option><option value="sglang">SGLang</option><option value="generic">Other, with an OpenAI-compatible API</option></select>
        </label>
        <label class="field"><span>Name</span><input v-model="form.name" placeholder="GPU 1" required /></label>
      </template>
      <p v-else-if="editing.in_file" class="quiet">This provider is set in meterhouse.toml. Change it there.</p>

      <label v-if="editing === 'new' || !editing.built_in" class="field">
        <span>Address</span>
        <input v-model="form.base_url" type="url" placeholder="http://gpu1:8000/v1" required :disabled="editing !== 'new' && editing.in_file" />
      </label>
      <label v-if="editing === 'new' || !['sign-in', 'claude-login'].includes(editing.auth)" class="field">
        <span>API key</span>
        <input v-model="form.key" type="password" autocomplete="off" :disabled="editing !== 'new' && editing.key_in_file" :required="editing !== 'new' && !!editing.problem" :placeholder="editing !== 'new' && editing.has_key ? 'Saved. Type a new one to replace it' : ''" />
        <small v-if="editing === 'new'">Only if your server asks for one</small>
        <small v-else-if="editing.key_in_file">Set in secrets.env</small>
      </label>
      <fieldset v-if="editing === 'new'">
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
        <button v-if="editing === 'new' || !editing.built_in || !['sign-in', 'claude-login'].includes(editing.auth)" class="button main">Save</button>
      </div>
    </form>
  </Modal>
</template>

<style scoped>
.sr { position: absolute; clip-path: inset(50%); }
.own { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px; padding: 14px 16px; border-top: 1px solid var(--line); background: var(--sunken); border-radius: 0 0 var(--radius) var(--radius); }
fieldset { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; margin: 0; padding: 0; border: 0; }
legend { margin-bottom: 8px; padding: 0; font-weight: 500; }
fieldset small { grid-column: 1 / -1; }
@media (max-width: 720px) { .number { display: none; } }
</style>
