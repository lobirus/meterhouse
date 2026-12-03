<script setup lang="ts">
import { ref } from 'vue'
import { api, type Model, type Named } from '../api'
import { label, lastMonth } from '../filters'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, notify } from '../state'
import Grid from '../ui/Grid.vue'

type Row = Model & { usage?: Named }
const models = ref<Row[]>()
const load = async () => {
  const [list, usage] = await Promise.all([api<Model[]>('models'), api<Named[]>(`usage?by=target&${lastMonth()}`)])
  const used = new Map(usage.map((u) => [u.name, u]))
  models.value = list.map((m) => ({ ...m, usage: used.get(m.name) }))
}
attempt(load)

const price = (dollars: number | null) => (dollars === null ? null : dollars * 1e9)
const columns: Column<Row>[] = [
  { id: 'name', title: 'Model', value: (m) => m.name, width: 320 },
  { id: 'provider', title: 'Provider', value: (m) => m.provider, width: 140, filter: true },
  { id: 'billing', title: 'Billing', value: (m) => label(m.billing), width: 120, filter: true },
  { id: 'input_price', title: 'Input per 1M', type: 'price', value: (m) => price(m.input_price), width: 125 },
  { id: 'output_price', title: 'Output per 1M', type: 'price', value: (m) => price(m.output_price), width: 130 },
  ...usageColumns<Row>((m) => m.usage, ['cost', 'requests', 'slowest'], ' (30d)'),
]
const copy = (name: string) => navigator.clipboard?.writeText(name).then(() => notify(`Copied ${name}`))
</script>

<template>
  <div class="head">
    <div>
      <h1>Models</h1>
      <p>Apps can ask for any of these by name. Click one to copy its name.</p>
    </div>
  </div>
  <Grid name="Models" :columns="columns" :rows="models" :id="(m) => m.name" sort="name" opens @open="copy($event.name)" @refresh="attempt(load)">
    <template #cell-name="{ row }"><code>{{ row.name }}</code></template>
    <template #empty><h2>No models</h2><p>No provider is connected, or nothing matches these filters.</p></template>
  </Grid>
</template>
