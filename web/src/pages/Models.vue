<script setup lang="ts">
import { ref } from 'vue'
import { api, type Model, type Named, type Price } from '../api'
import { label, lastMonth } from '../filters'
import { count, exactMoney, money, seconds } from '../format'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, is } from '../state'
import Copy from '../ui/Copy.vue'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'

type Row = Model & { usage?: Named }
const admin = is('admin')
const models = ref<Row[]>()
const open = ref<Row>()
const load = async () => {
  const [list, usage] = await Promise.all([api<Model[]>('models'), api<Named[]>(`usage?by=target&${lastMonth()}`)])
  const used = new Map(usage.map((u) => [u.name, u]))
  models.value = list.map((m) => ({ ...m, usage: used.get(m.name) }))
  open.value = models.value.find((m) => m.name === open.value?.name)
}
attempt(load)

const price = (dollars?: number | null) => (dollars == null ? null : dollars * 1e9)
const reads = (m: Model) => m.facts?.modalities.input.map((x) => ({ text: 'Text', image: 'Pictures', audio: 'Sound', video: 'Video', pdf: 'PDF' })[x] ?? x).join(', ') || null
const can = (m: Model) => [m.facts?.tool_call && 'Use tools', m.facts?.reasoning && 'Think first'].filter(Boolean).join(', ') || null
const columns: Column<Row>[] = [
  { id: 'name', title: 'Model', value: (m) => m.name, width: 270 },
  { id: 'provider', title: 'Provider', value: (m) => m.provider, width: 130, filter: true },
  { id: 'billing', title: 'Billing', value: (m) => label(m.billing), width: 110, filter: true, hidden: true },
  { id: 'context', title: 'Context', type: 'count', value: (m) => m.facts?.limit.context || null, width: 85 },
  { id: 'reads', title: 'Reads', value: reads, width: 170, filter: true },
  { id: 'can', title: 'Can', value: can, width: 150, filter: true, hidden: true },
  { id: 'released', title: 'Released', value: (m) => m.facts?.release_date ?? null, width: 100 },
  { id: 'status', title: 'Status', value: (m) => (m.failing ? 'Keeps failing' : m.facts?.status === 'deprecated' ? 'Going away' : 'Ready'), width: 120, filter: true, hidden: true },
  { id: 'input_price', title: 'Input per 1M', type: 'price', value: (m) => price(m.input_price), width: 110 },
  { id: 'output_price', title: 'Output per 1M', type: 'price', value: (m) => price(m.output_price), width: 120 },
  ...usageColumns<Row>((m) => m.usage, ['cost', 'requests'], ' (30d)'),
]
const facts = (m: Row): [string, string | null | undefined | false][] => [
  ['Provider', m.provider], ['Billing', label(m.billing)], ['Context', m.facts?.limit.context && `${count(m.facts.limit.context)} tokens`],
  ['Longest answer', m.facts?.limit.output && `${count(m.facts.limit.output)} tokens`], ['Reads', reads(m)], ['Can', can(m)],
  ['Released', m.facts?.release_date], ['Open weights', m.facts?.open_weights && 'Yes'],
] as [string, string | null][]
const used = (u: Named): [string, string][] => [
  ['Cost', money(u.cost_nanousd + u.seat_value_nanousd)], ['Requests', count(u.requests)], ['Failed', count(u.errors)], ['Typical time', seconds(u.p50_ms)],
]
const prices: [keyof Price, string][] = [['input', 'Input'], ['output', 'Output'], ['cache_read', 'Read from cache'], ['cache_write', 'Written to cache']]

/** A price of one's own, in dollars per million tokens. */
const own = ref<Record<keyof Price, number | ''>>()
const edit = (m: Row) => (own.value = { input: m.price?.input ?? '', output: m.price?.output ?? '', cache_read: m.price?.cache_read ?? '', cache_write: m.price?.cache_write ?? '' })
const save = (value: Price | null) => attempt(async () => {
  await api('prices', 'PUT', { model: open.value!.name, price: value })
  own.value = undefined
  await load()
})
const submit = () => {
  const o = own.value!
  save({ input: +o.input, output: +o.output, cache_read: o.cache_read === '' ? +o.input : o.cache_read, cache_write: o.cache_write === '' ? +o.input : o.cache_write })
}
function show(m: Row) {
  own.value = undefined
  open.value = open.value?.name === m.name ? undefined : m
}
</script>

<template>
  <div class="head">
    <div>
      <h1>Models</h1>
      <p>Apps can ask for any of these by name.</p>
    </div>
  </div>
  <Grid name="Models" :columns="columns" :rows="models" :id="(m) => m.name" sort="name" opens :current="open?.name" @open="show" @refresh="attempt(load)">
    <template #cell-status="{ row }"><span class="status" :class="row.failing ? 'bad' : row.facts?.status === 'deprecated' ? 'warn' : 'good'">{{ row.failing ? 'Keeps failing' : row.facts?.status === 'deprecated' ? 'Going away' : 'Ready' }}</span></template>
    <template #empty><h2>No models</h2><p>No provider is connected, or nothing matches these filters.</p></template>
  </Grid>

  <Drawer v-if="open" :title="open.name.slice(open.provider.length + 1)" @close="open = undefined">
    <p v-if="open.facts?.description" class="quiet">{{ open.facts.description }}</p>
    <div class="name"><Copy :text="open.name" /></div>
    <section>
      <dl><template v-for="[name, value] in facts(open).filter((f) => f[1])" :key="name"><dt>{{ name }}</dt><dd>{{ value }}</dd></template></dl>
    </section>
    <section>
      <h3>Price per million tokens</h3>
      <form v-if="own" class="form" @submit.prevent="submit">
        <div class="two"><label v-for="[id, title] in prices" :key="id" class="field"><span>{{ title }}</span><input v-model.number="own[id]" type="number" min="0" step="any" :required="id === 'input' || id === 'output'" /></label></div>
        <p class="quiet small">In dollars. New requests use it.</p>
        <div class="actions end"><button type="button" class="button" @click="own = undefined">Cancel</button><button class="button main">Save</button></div>
      </form>
      <template v-else>
        <dl v-if="open.price">
          <template v-for="[id, title] in prices.filter(([id]) => open!.price![id] !== null)" :key="id"><dt>{{ title }}</dt><dd>{{ exactMoney(open.price[id]! * 1e9) }}</dd></template>
          <template v-for="t in open.tiers" :key="t.min_prompt_tokens"><dt>From {{ count(t.min_prompt_tokens) }} tokens</dt><dd>{{ exactMoney(t.input * 1e9) }} in, {{ exactMoney(t.output * 1e9) }} out</dd></template>
        </dl>
        <p v-else class="quiet">Not known, so its requests have no cost.</p>
        <p v-if="open.own_price" class="quiet small">This is your own price.</p>
        <div v-if="admin" class="actions">
          <button type="button" class="button" @click="edit(open)">{{ open.own_price ? 'Change' : 'Set your own price' }}</button>
          <button v-if="open.own_price" type="button" class="button" @click="save(null)">Use the known price</button>
        </div>
      </template>
    </section>
    <section v-if="open.usage">
      <h3>Last 30 days</h3>
      <dl><template v-for="[name, value] in used(open.usage)" :key="name"><dt>{{ name }}</dt><dd>{{ value }}</dd></template></dl>
    </section>
    <div class="actions links">
      <RouterLink class="button" :to="{ path: '/try', query: { model: open.name } }">Try it</RouterLink>
      <RouterLink class="button" :to="{ path: '/requests', query: { provider: open.provider, model: open.name.slice(open.provider.length + 1) } }">Its requests</RouterLink>
    </div>
  </Drawer>
</template>

<style scoped>
.name { margin-top: 12px; }
section { margin-top: 20px; padding-top: 16px; border-top: 1px solid var(--line); }
dl { display: grid; grid-template-columns: 150px 1fr; gap: 6px 16px; }
h3 { margin-bottom: 8px; }
dt { color: var(--ink-2); }
dd { overflow-wrap: anywhere; font-variant-numeric: tabular-nums; }
.two { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
section > .actions, section > p { margin-top: 12px; }
.links { margin-top: 20px; }
</style>
