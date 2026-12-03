<script setup lang="ts">
import { onUnmounted, reactive, ref, watch } from 'vue'
import { api, type Named, type Request } from '../api'
import { ago, count, exactMoney, seconds } from '../format'
import { attempt, state } from '../state'
import Modal from '../ui/Modal.vue'

const rows = ref<Request[]>()
const more = ref(false)
const open = ref<Request>()
const filter = reactive({ email: '', provider: '', model: '', outcome: '' })
const choices = reactive<Record<'email' | 'provider' | 'model', string[]>>({ email: [], provider: [], model: [] })

const ask = (before?: number) => {
  const set = Object.entries({ ...filter, before: before ? String(before) : '' }).filter(([, v]) => v)
  return api<Request[]>(`requests?${new URLSearchParams(set)}`)
}

const reload = () => attempt(async () => {
  rows.value = await ask()
  more.value = rows.value.length === 50
})
watch(filter, reload, { immediate: true })

const older = () => attempt(async () => {
  const next = await ask(rows.value!.at(-1)!.id)
  rows.value!.push(...next)
  more.value = next.length === 50
})

// New requests appear on their own, until someone has scrolled back through older ones.
const timer = setInterval(async () => {
  if (document.hidden || open.value || !rows.value || rows.value.length > 50) return
  rows.value = await ask().catch(() => rows.value)
}, 5000)
onUnmounted(() => clearInterval(timer))

attempt(async () => {
  const from = encodeURIComponent(new Date(Date.now() - 90 * 864e5).toISOString())
  const names = async (by: string) => (await api<Named[]>(`usage?by=${by}&from=${from}`)).map((r) => r.name).sort()
  ;[choices.provider, choices.model] = await Promise.all([names('provider'), names('model')])
  if (state.me?.role === 'admin') choices.email = await names('user')
})

const outcome = (r: Request) => ({ ok: ['Done', 'good'], error: ['Failed', 'bad'], cancelled: ['Cancelled', ''] })[r.outcome]
const input = (r: Request) => (r.input_tokens ?? 0) + (r.cache_read_tokens ?? 0) + (r.cache_write_tokens ?? 0)
const cost = (r: Request) => (r.cost_nanousd === null ? (r.outcome === 'error' ? '–' : 'Unpriced') : exactMoney(r.cost_nanousd))

function details(r: Request): [string, string][] {
  const rows: [string, string | null][] = [
    ['Time', new Date(r.started_at).toLocaleString('en-GB')],
    ['Person', r.email],
    ['Key', `${r.key}…`],
    ['Project', r.project],
    ['Tags', r.tags.join(', ')],
    ['Asked for', r.requested_model],
    ['Answered by', `${r.provider}/${r.model}`],
    ['Providers tried', r.attempts > 1 ? String(r.attempts) : null],
    ['Problem', r.error && `${r.error} (${r.status})`],
    ['Input tokens', r.input_tokens === null ? 'Not reported' : count(r.input_tokens)],
    ['Cached tokens', r.cache_read_tokens ? count(r.cache_read_tokens) : null],
    ['Tokens written to cache', r.cache_write_tokens ? count(r.cache_write_tokens) : null],
    ['Output tokens', r.output_tokens === null ? 'Not reported' : count(r.output_tokens)],
    [r.billing === 'seat' ? 'Subscription value' : 'Cost', cost(r)],
    ['First words after', r.first_byte_ms === null ? null : seconds(r.first_byte_ms)],
    ['Finished after', seconds(r.duration_ms)],
  ]
  return rows.filter((row): row is [string, string] => !!row[1])
}
</script>

<template>
  <div class="head">
    <div>
      <h1>Requests</h1>
      <p>What was asked of which model, and what it cost. Prompts and answers are not stored.</p>
    </div>
  </div>
  <div class="filters">
    <select v-if="choices.email.length" v-model="filter.email" aria-label="Person"><option value="">Everyone</option><option v-for="c in choices.email" :key="c">{{ c }}</option></select>
    <select v-model="filter.provider" aria-label="Provider"><option value="">All providers</option><option v-for="c in choices.provider" :key="c">{{ c }}</option></select>
    <select v-model="filter.model" aria-label="Model"><option value="">All models</option><option v-for="c in choices.model" :key="c">{{ c }}</option></select>
    <select v-model="filter.outcome" aria-label="Result"><option value="">All results</option><option value="ok">Done</option><option value="error">Failed</option><option value="cancelled">Cancelled</option></select>
  </div>

  <div v-if="rows" class="panel scroll">
    <table v-if="rows.length">
      <thead><tr><th>Model</th><th>Person</th><th>Result</th><th class="number">Input</th><th class="number">Output</th><th class="number">Cost</th><th class="number">Time</th><th>When</th></tr></thead>
      <tbody>
        <tr v-for="r in rows" :key="r.id" @click="open = r">
          <td><button class="row">{{ r.model }}</button><small>{{ r.provider }}</small></td>
          <td>{{ r.email }}<small v-if="r.project">{{ r.project }}</small></td>
          <td><span class="status" :class="outcome(r)[1]">{{ outcome(r)[0] }}</span></td>
          <td class="number">{{ r.input_tokens === null ? '–' : count(input(r)) }}</td>
          <td class="number">{{ r.output_tokens === null ? '–' : count(r.output_tokens) }}</td>
          <td class="number">{{ cost(r) }}<small v-if="r.billing === 'seat'">subscription</small></td>
          <td class="number">{{ seconds(r.duration_ms) }}</td>
          <td class="when">{{ ago(r.started_at) }}</td>
        </tr>
      </tbody>
    </table>
    <div v-else class="empty"><h2>No requests</h2><p>{{ Object.values(filter).some(Boolean) ? 'Nothing matches these filters.' : 'They show up here as soon as an app uses a Meterhouse key.' }}</p></div>
  </div>
  <p v-if="more" class="more"><button class="button" @click="older">Show older requests</button></p>

  <Modal v-if="open" title="Request" @close="open = undefined">
    <dl><template v-for="[name, value] in details(open)" :key="name"><dt>{{ name }}</dt><dd>{{ value }}</dd></template></dl>
  </Modal>
</template>

<style scoped>
tbody tr { cursor: pointer; }
tbody tr:hover { background: var(--sunken); }
.row { padding: 0; border: 0; background: none; text-align: left; cursor: pointer; }
.when { white-space: nowrap; }
.more { margin-top: 16px; text-align: center; }
dl { display: grid; grid-template-columns: auto 1fr; gap: 8px 20px; }
dt { color: var(--ink-2); }
dd { overflow-wrap: anywhere; }
</style>
