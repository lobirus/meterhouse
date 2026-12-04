<script setup lang="ts">
import { Radio } from '@lucide/vue'
import { computed, onUnmounted, ref, shallowRef, watch } from 'vue'
import { api, type Request, type Usage } from '../api'
import { label, useReport } from '../filters'
import { dateTime, exactMoney, number, seconds } from '../format'
import type { Column } from '../grid'
import { filled, nothing } from '../metrics'
import { attempt, is } from '../state'
import Conversation from '../ui/Conversation.vue'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'
import Period from '../ui/Period.vue'

const { filters, period, query, fields } = useReport()
const grid = ref<{ refresh: (quietly?: boolean) => Promise<void>; page: number; sort: string }>()
const open = ref<Request>()
const live = ref(true)

const usage = shallowRef<Usage>(nothing)
const question = computed(() => query())
const sumUp = async () => (usage.value = (await api<Usage[]>(`usage?${question.value}`))[0] ?? nothing)
watch(question, () => attempt(sumUp), { immediate: true })
const load = computed(() => {
  const range = period.value
  question.value
  return ({ before, ...page }: { sort: string; limit: number; offset: number; before?: Date }) =>
    api<Request[]>(`requests?${query(page, before && range.open ? { ...range, to: before, open: false } : range)}`)
})

// New requests appear on their own at the top of the newest.
const timer = setInterval(() => {
  if (!live.value || document.hidden || !period.value.open || grid.value?.page || grid.value?.sort !== '-started_at') return
  Promise.all([grid.value.refresh(true), sumUp()]).catch(() => {})
}, 5000)
onUnmounted(() => clearInterval(timer))

const wide = !is('user')
// These names are also how the server sorts.
const columns: Column<Request>[] = [
  { id: 'started_at', title: 'Time', type: 'date', value: (r) => r.started_at, width: 135 },
  { id: 'email', title: 'Person', value: (r) => r.email, width: 180, hidden: !wide },
  { id: 'team', title: 'Team', value: (r) => r.team, width: 120, hidden: true },
  { id: 'project', title: 'Project', value: (r) => r.project, width: 115 },
  { id: 'model', title: 'Model', value: (r) => r.model, width: 170 },
  { id: 'provider', title: 'Provider', value: (r) => r.provider, width: 115 },
  { id: 'outcome', title: 'Result', value: (r) => label(r.outcome), width: 105 },
  { id: 'input_tokens', title: 'Input', type: 'number', value: (r) => r.input_tokens, width: 80, total: true },
  { id: 'cache_read_tokens', title: 'From cache', type: 'number', value: (r) => r.cache_read_tokens, width: 105, total: true, hidden: true },
  { id: 'cache_write_tokens', title: 'To cache', type: 'number', value: (r) => r.cache_write_tokens, width: 95, hidden: true },
  { id: 'output_tokens', title: 'Output', type: 'number', value: (r) => r.output_tokens, width: 80, total: true },
  { id: 'cost_nanousd', title: 'Cost', type: 'price', value: (r) => r.cost_nanousd, width: 85, total: true },
  { id: 'billing', title: 'Billing', value: (r) => label(r.billing), width: 110, hidden: true },
  { id: 'duration_ms', title: 'Duration', type: 'time', value: (r) => r.duration_ms, width: 90 },
  { id: 'first_byte_ms', title: 'First words', type: 'time', value: (r) => r.first_byte_ms, width: 110, hidden: true },
  { id: 'requested_model', title: 'Asked for', value: (r) => r.requested_model, width: 190, hidden: true },
  { id: 'key', title: 'Key', value: (r) => r.key, width: 110, hidden: true },
  { id: 'app', title: 'App', value: (r) => r.app, width: 130, hidden: true },
  { id: 'session', title: 'Conversation', value: (r) => r.session, width: 130, hidden: true },
  { id: 'tags', title: 'Tags', value: (r) => r.tags.join(', '), width: 130, hidden: true },
  { id: 'attempts', title: 'Providers tried', type: 'number', value: (r) => r.attempts, width: 130, hidden: true },
  { id: 'status', title: 'Status code', type: 'number', value: (r) => r.status, width: 110, hidden: true },
  { id: 'error', title: 'Problem', value: (r) => r.error, width: 200, hidden: true },
  { id: 'api', title: 'API', value: (r) => label(r.api), width: 130, hidden: true },
]
const totals = computed(() => ({
  input_tokens: usage.value.input_tokens, cache_read_tokens: usage.value.cache_read_tokens, cache_write_tokens: usage.value.cache_write_tokens,
  output_tokens: usage.value.output_tokens, cost_nanousd: usage.value.cost_nanousd + usage.value.seat_value_nanousd,
}))
const tone = (r: Request) => ({ ok: 'good', error: 'bad', cancelled: '' })[r.outcome]

const inputOf = (r: Request) => r.parts!.reduce((a, b) => a + b, 0)
const some = (n: number | null) => (n === null ? 'Not reported' : number(n))
function details(r: Request): [string, [string, string | null | false][]][] {
  return [
    ['Who', [['Person', r.email], ['Team', r.team], ['Key', `${r.key}…`], ['Project', r.project], ['App', r.app], ['Conversation', r.session], ['Tags', r.tags.join(', ')]]],
    ['Answer', [
      ['Asked for', r.requested_model], ['Answered by', `${r.provider}/${r.model}`], ['Providers tried', r.attempts > 1 && String(r.attempts)],
      ['Problem', r.error], ['Status code', String(r.status)], ['Streamed', r.streamed ? 'Yes' : 'No'], ['From memory', r.cached && 'Yes'],
    ]],
    ['Tokens and cost', [
      ['Input', some(r.input_tokens)], ['Input from cache', some(r.cache_read_tokens)], ['Written to cache', some(r.cache_write_tokens)], ['Output', some(r.output_tokens)],
      [r.billing === 'seat' ? 'Subscription value' : 'Cost', r.cost_nanousd === null ? 'No known price' : exactMoney(r.cost_nanousd)],
    ]],
    ['Time', [['Started', dateTime(r.started_at)], ['First words after', r.first_byte_ms !== null && seconds(r.first_byte_ms)], ['Finished after', seconds(r.duration_ms)]]],
  ]
}
</script>

<template>
  <div class="head"><h1>Requests</h1><Period /></div>
  <Grid
    ref="grid" name="Requests" :columns="columns" :load="load" :count="usage.requests" :totals="totals" :fields="fields" :id="(r) => r.id"
    sort="-started_at" opens :current="open?.id" @open="open = open?.id === $event.id ? undefined : $event" @refresh="attempt(sumUp)"
  >
    <template #tools><button type="button" class="button live" :aria-pressed="live" title="Show new requests as they come in" @click="live = !live"><Radio :size="15" />Live</button></template>
    <template #cell-outcome="{ row }"><span class="status" :class="tone(row)">{{ label(row.outcome) }}</span></template>
    <template #empty><h2>No requests</h2><p>Nothing matches this period and these filters.</p></template>
  </Grid>

  <Drawer v-if="open" title="Request" @close="open = undefined">
    <p class="status" :class="tone(open)">{{ label(open.outcome) }}</p>
    <section v-for="[title, rows] in details(open)" :key="title">
      <h3>{{ title }}</h3>
      <dl><template v-for="[name, value] in rows.filter((r) => r[1])" :key="name"><dt>{{ name }}</dt><dd>{{ value }}</dd></template></dl>
    </section>
    <section v-if="open.parts">
      <h3>What filled the input</h3>
      <dl class="parts"><template v-for="(n, name) in filled(open.parts)" :key="name"><dt>{{ name }}</dt><dd><span class="meter"><i :style="{ width: `${(n / Math.max(1, inputOf(open))) * 100}%` }" /></span>{{ number(n) }}</dd></template></dl>
    </section>
    <Conversation v-if="open.kept" :id="open.id" :key="open.id" />
    <div class="actions">
      <button v-if="wide" type="button" class="button" @click="filters.set({ user: open.email })">This person's requests</button>
      <button type="button" class="button" @click="filters.set({ model: open.model })">Requests to this model</button>
      <button v-if="open.session" type="button" class="button" @click="filters.set({ session: open.session! })">This conversation</button>
    </div>
  </Drawer>
</template>

<style scoped>
.live[aria-pressed='true'] svg { color: var(--good); }
section { margin-top: 18px; padding-top: 14px; border-top: 1px solid var(--line); }
dl { display: grid; grid-template-columns: 150px 1fr; gap: 6px 16px; margin-top: 8px; }
dt { color: var(--ink-2); }
dd { overflow-wrap: anywhere; font-variant-numeric: tabular-nums; }
.parts dd { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.parts .meter { width: 101px; }
.actions { margin-top: 20px; }
</style>
