<script setup lang="ts">
import { ChartColumn, Table2, TrendingDown, TrendingUp } from '@lucide/vue'
import { computed, ref, shallowRef, watch } from 'vue'
import { api, type Named, type Trend, type Usage } from '../api'
import { isoDay, label, useReport, type Step } from '../filters'
import { count } from '../format'
import { show, type Column } from '../grid'
import { bucketTitle, buckets, colourSlots, metrics, nothing, usageColumns, type Metric, type MetricId } from '../metrics'
import { attempt, is } from '../state'
import Chart, { type Series } from '../ui/Chart.vue'
import FilterBar from '../ui/FilterBar.vue'
import Grid from '../ui/Grid.vue'
import Period from '../ui/Period.vue'
import Views from '../ui/Views.vue'

const { filters, period, query, fields, renew } = useReport()
const groups: Record<string, string> = {
  model: 'Model', provider: 'Provider', ...(is('user') ? {} : { user: 'Person' }), ...(is('admin', 'viewer') ? { team: 'Team' } : {}), project: 'Project', key: 'Key', tag: 'Tag', error: 'Problem',
}
const by = computed(() => (filters.one('by') in groups ? filters.one('by') : 'model'))
const metric = computed(() => (filters.one('show') in metrics ? filters.one('show') : 'cost') as MetricId)
const shown = computed<Metric>(() => metrics[metric.value])
const steps = computed<Step[]>(() => (period.value.days <= 2 ? ['hour'] : period.value.days <= 14 ? ['hour', 'day'] : period.value.days <= 92 ? ['day', 'week'] : ['week', 'month', 'day']))
const step = computed(() => steps.value.find((s) => s === filters.one('step')) ?? (period.value.days > 2 && period.value.days <= 92 ? 'day' : steps.value[0]!))

const now = shallowRef<Usage>()
const before = shallowRef<Usage>(nothing)
const trend = shallowRef<Trend[]>([])
const split = shallowRef<Trend[]>([])
const rows = shallowRef<Named[]>()
const earlier = shallowRef(new Map<string, Named>())
const loading = ref(false)

async function load() {
  loading.value = true
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
  const asked = question.value
  const earlierPeriod = { ...period.value, ...period.value.before, open: false }
  await attempt(async () => {
    const [total, old, all, parts, list, oldList] = await Promise.all([
      api<Usage[]>(`usage?${query()}`),
      api<Usage[]>(`usage?${query({}, earlierPeriod)}`),
      api<Trend[]>(`trend?${query({ step: step.value, zone })}`),
      api<Trend[]>(`trend?${query({ by: by.value, step: step.value, zone })}`),
      api<Named[]>(`usage?${query({ by: by.value })}`),
      api<Named[]>(`usage?${query({ by: by.value }, earlierPeriod)}`),
    ])
    if (asked !== question.value) return
    ;[now.value, before.value, trend.value, split.value, rows.value] = [total[0] ?? nothing, old[0] ?? nothing, all, parts, list]
    earlier.value = new Map(oldList.map((r) => [r.name, r]))
  })
  loading.value = false
}
const question = computed(() => query({ by: by.value, step: step.value }))
watch(question, load, { immediate: true })
const refresh = () => {
  renew()
  load()
}

const times = computed(() => buckets(period.value.from, period.value.to, step.value))
function values(list: Trend[], m: Metric) {
  const at = new Map(list.map((t) => [t.at, m.value(t)]))
  return times.value.map((t) => at.get(t) ?? (m.adds ? 0 : null))
}
const tiles = computed(() => Object.entries(metrics as Record<string, Metric>).map(([id, m]) => {
  const [value, old] = [m.value(now.value ?? nothing), m.value(before.value)]
  const line = values(trend.value, m)
  const top = Math.max(...line.map(Number), 1e-9)
  const change = old ? value / old - 1 : 0
  return {
    id, title: m.title, value: show(m.type, value),
    same: Math.abs(change) < 0.005, change: old ? `${Math.abs(change * 100) >= 1000 ? '>999' : Math.abs(change * 100).toFixed(0)}%` : '', up: change > 0,
    tone: !m.more || Math.abs(change) < 0.005 ? '' : (change > 0) === (m.more === 'better') ? 'good' : 'bad',
    line: line.flatMap((v, i) => (v === null ? [] : `${(i / Math.max(1, line.length - 1)) * 100},${27 - (v / top) * 25}`)).join(' '),
  }
}))

const series = computed<Series[]>(() => {
  const m = shown.value
  const ranked = [...(rows.value ?? [])].sort((a, b) => (m.adds ? m.value(b) - m.value(a) : b.requests - a.requests)).filter((r) => !m.adds || m.value(r))
  // Lines get hard to tell apart sooner than stacked columns.
  const names = ranked.slice(0, m.adds ? 7 : 4).map((r) => r.name)
  const slots = colourSlots(by.value, names)
  const list = names.map((name, i) => ({ name, title: label(name), slot: slots[i]!, values: values(split.value.filter((t) => t.name === name), m) }))
    .sort((a, b) => a.slot - b.slot).map(({ slot, ...s }) => ({ ...s, colour: `var(--s${slot})` }))
  const rest = split.value.filter((t) => !names.includes(t.name))
  if (m.adds && ranked.length > names.length) {
    const other = new Map<string, number>()
    for (const t of rest) other.set(t.at, (other.get(t.at) ?? 0) + m.value(t))
    list.push({ name: ' others', title: ranked.length - names.length === 1 ? '1 other' : `${ranked.length - names.length} others`, colour: 'var(--s0)', values: times.value.map((t) => other.get(t) ?? 0) })
  }
  return list
})

// The same values as a table, to read exactly or to export.
const table = computed(() => filters.one('as') === 'table')
interface Moment { at: string; values: (number | null)[] }
const moments = computed<Moment[]>(() => times.value.map((at, i) => ({ at, values: series.value.map((s) => s.values[i]!) })).reverse())
const momentColumns = computed<Column<Moment>[]>(() => [
  { id: 'at', title: { hour: 'Hour', day: 'Day', week: 'Week', month: 'Month' }[step.value], type: 'date', value: (m) => m.at, width: 150 },
  ...series.value.map((s, i): Column<Moment> => ({ id: s.name, title: s.title, type: shown.value.type, value: (m) => m.values[i] ?? null, width: 150, total: shown.value.adds })),
])

function zoom(first: number, last: number) {
  const end = new Date(times.value[last]!)
  if (step.value === 'month') end.setMonth(end.getMonth() + 1, 0)
  if (step.value === 'week') end.setDate(end.getDate() + 6)
  filters.set({ from: times.value[first]!.slice(0, 10), to: isoDay(end > new Date() ? new Date() : end), period: undefined })
}

const chartName = computed(() => `${shown.value.title} by ${groups[by.value]!.toLowerCase()}`)
const gridName = computed(() => `Usage by ${groups[by.value]!.toLowerCase()}`)
const worth = (u?: Usage) => (u ? u.cost_nanousd + u.seat_value_nanousd : 0)
const all = computed(() => (rows.value ?? []).reduce((sum, r) => sum + worth(r), 0))
const columns = computed<Column<Named>[]>(() => [
  { id: 'name', title: groups[by.value]!, value: (r) => label(r.name), width: 200 },
  { id: 'share', title: 'Share of cost', type: 'percent', value: (r) => (all.value ? worth(r) / all.value : 0), width: 150 },
  ...usageColumns<Named>((r) => r, ['cost', 'seats', 'requests', 'errors', 'tokens', 'slowest']),
  { id: 'change', title: 'Change in cost', type: 'change', width: 130, value: (r) => { const old = worth(earlier.value.get(r.name)); return old ? worth(r) / old - 1 : null } },
])
/** Opens the requests behind a row, with the same filters. */
const drill = (row: Named) => filters.set({ [by.value]: [row.name], by: by.value === 'model' ? 'user' : 'model' })
</script>

<template>
  <div class="head">
    <h1>Overview</h1>
    <div class="actions"><Views name="Overview" :grid="gridName" /><Period /></div>
  </div>
  <FilterBar :fields="fields" placeholder="Search usage" class="filters" />

  <div :class="{ loading }">
    <div class="tiles panel">
      <button v-for="t in tiles" :key="t.id" type="button" :aria-pressed="metric === t.id" @click="filters.set({ show: t.id })">
        <span>{{ t.title }}</span>
        <strong>{{ t.value }}</strong>
        <small v-if="t.change && t.same" class="faint">Same as before</small>
        <small v-else-if="t.change" :class="t.tone"><TrendingUp v-if="t.up" :size="13" /><TrendingDown v-else :size="13" />{{ t.change }}<span class="faint">vs before</span></small>
        <small v-else class="faint">No data before</small>
        <svg viewBox="0 0 100 28" preserveAspectRatio="none" aria-hidden="true"><polyline :points="t.line" /></svg>
      </button>
    </div>

    <section class="panel chart">
      <header>
        <h2>{{ chartName }}</h2>
        <label>Split by <select :value="by" @change="filters.set({ by: ($event.target as HTMLSelectElement).value })"><option v-for="(title, id) in groups" :key="id" :value="id">{{ title }}</option></select></label>
        <div v-if="steps.length > 1" class="tabs" aria-label="Step"><button v-for="s in steps" :key="s" type="button" :aria-pressed="step === s" @click="filters.set({ step: s })">{{ s[0]!.toUpperCase() + s.slice(1) }}</button></div>
        <div class="tabs" aria-label="Show as">
          <button type="button" :aria-pressed="!table" title="Chart" aria-label="Chart" @click="filters.set({ as: undefined })"><ChartColumn :size="15" /></button>
          <button type="button" :aria-pressed="table" title="Table" aria-label="Table" @click="filters.set({ as: 'table' })"><Table2 :size="15" /></button>
        </div>
      </header>
      <Grid v-if="table" :key="chartName" :name="chartName" outside :columns="momentColumns" :rows="moments" :id="(m) => m.at" sort="-at" @refresh="refresh">
        <template #cell-at="{ row }">{{ bucketTitle(row.at, step, true) }}</template>
      </Grid>
      <Chart
        v-else
        :series="series" :stacked="shown.adds" :format="(n) => show(shown.type, n)" :label="chartName"
        :titles="times.map((t) => bucketTitle(t, step))" :long-titles="times.map((t) => bucketTitle(t, step, true))" @zoom="zoom"
      />
      <p v-if="now?.unpriced" class="quiet small">{{ count(now.unpriced) }} {{ now.unpriced === 1 ? 'request has' : 'requests have' }} no known price and {{ now.unpriced === 1 ? 'is' : 'are' }} not in the cost.</p>
    </section>

    <Grid :key="by" :name="gridName" outside :columns="columns" :rows="rows" :id="(r) => r.name" sort="-cost" opens @open="drill" @refresh="refresh">
      <template #cell-share="{ row }"><span class="share"><i :style="{ width: `${all ? (worth(row) / all) * 100 : 0}%` }" /></span>{{ all ? ((worth(row) / all) * 100).toFixed(0) : 0 }}%</template>
      <template #empty>
        <h2>No requests in this period</h2>
        <p>Connect an app with a Meterhouse key, and its usage shows up here.</p>
        <RouterLink class="button main" to="/start">Connect an app</RouterLink>
      </template>
    </Grid>
  </div>
</template>

<style scoped>
.filters { margin-bottom: 12px; }
.loading { opacity: 0.7; }
.tiles { display: grid; grid-template-columns: repeat(8, 1fr); overflow: hidden; }
.tiles button { position: relative; display: grid; align-content: start; gap: 1px; min-height: 112px; padding: 12px 14px 34px; border: 0; background: none; text-align: left; cursor: pointer; box-shadow: 1px 1px var(--line); }
.tiles button:hover { background: var(--hover); }
.tiles button[aria-pressed='true'] { background: var(--accent-wash); box-shadow: inset 0 2px var(--accent), 1px 1px var(--line); }
.tiles button > span { color: var(--ink-2); font-size: 12px; font-weight: 500; white-space: nowrap; }
.tiles strong { font-size: 21px; font-weight: 600; line-height: 1.3; letter-spacing: -0.01em; }
.tiles small { display: flex; align-items: center; gap: 4px; font-size: 12px; white-space: nowrap; }
.tiles svg[viewBox='0 0 100 28'] { position: absolute; left: 14px; right: 14px; bottom: 8px; width: calc(100% - 28px); height: 22px; }
polyline { fill: none; stroke: var(--accent); stroke-width: 1.5; vector-effect: non-scaling-stroke; opacity: 0.8; }
.chart { margin: 12px 0; padding: 14px 16px; }
.chart header { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin-bottom: 8px; }
.chart header h2 { margin-right: auto; }
.chart header label { display: flex; align-items: center; gap: 8px; color: var(--ink-2); white-space: nowrap; }
.chart > p { margin-top: 8px; }
.chart :deep(.grid) { margin: 0 -16px -14px; border-width: 1px 0 0; border-radius: 0; }
.chart :deep(.grid h2) { display: none; }
.chart :deep(.frame) { max-height: 380px; }
.share { display: inline-block; width: 72px; height: 6px; margin-right: 10px; border-radius: 3px; background: var(--line); vertical-align: middle; overflow: hidden; }
.share i { display: block; height: 100%; background: var(--accent); }
@media (max-width: 1380px) { .tiles { grid-template-columns: repeat(4, 1fr); } }
@media (max-width: 720px) { .tiles { grid-template-columns: repeat(2, 1fr); } }
</style>
