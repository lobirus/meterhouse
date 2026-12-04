<script setup lang="ts">
import { ArrowDown, ArrowUp, ChartColumn, Table2 } from '@lucide/vue'
import { computed, ref, shallowRef, watch } from 'vue'
import { api, type Named, type Trend, type Usage } from '../api'
import { isoDay, label, useReport, type Step } from '../filters'
import { count } from '../format'
import { show, type Column } from '../grid'
import { bucketTitle, buckets, colourSlots, metrics, nothing, pieces, tokens, usageColumns, type Metric, type MetricId } from '../metrics'
import { attempt, is } from '../state'
import Chart, { type Series } from '../ui/Chart.vue'
import FilterBar from '../ui/FilterBar.vue'
import Grid from '../ui/Grid.vue'
import Period from '../ui/Period.vue'
import Views from '../ui/Views.vue'

const { filters, period, query, fields, renew } = useReport()
const known: Record<string, string> = {
  model: 'Model', provider: 'Provider', ...(is('user') ? {} : { user: 'Person' }), ...(is('admin', 'viewer') ? { team: 'Team' } : {}), project: 'Project', key: 'Key', app: 'App', session: 'Conversation', asked: 'Model asked for', tag: 'Tag', outcome: 'Result', error: 'Problem',
}
const metric = computed(() => (filters.one('show') in metrics ? filters.one('show') : 'cost') as MetricId)
const groups = computed(() => ({ ...known, ...(metric.value === 'tokens' && Object.fromEntries(Object.entries(pieces).map(([id, p]) => [id, p.title]))) }) as Record<string, string>)
const by = computed(() => (filters.one('by') in groups.value ? filters.one('by') : 'model'))
/** Splits the tokens of every request, instead of the requests. */
const piece = computed(() => pieces[by.value])
const cut = <U extends Usage>(u: U) => Object.entries(piece.value!.of(u)).filter(([, n]) => n).map(([name, n]) => ({ ...u, ...nothing, name, input_tokens: n }))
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
      piece.value ? [] : api<Trend[]>(`trend?${query({ by: by.value, step: step.value, zone })}`),
      piece.value ? [] : api<Named[]>(`usage?${query({ by: by.value })}`),
      piece.value ? [] : api<Named[]>(`usage?${query({ by: by.value }, earlierPeriod)}`),
    ])
    if (asked !== question.value) return
    ;[now.value, before.value, trend.value] = [total[0] ?? nothing, old[0] ?? nothing, all]
    ;[split.value, rows.value] = piece.value ? [all.flatMap(cut), cut(now.value)] : [parts, list]
    earlier.value = new Map((piece.value ? cut(before.value) : oldList).map((r) => [r.name, r]))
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
const readings = computed(() => Object.entries(metrics as Record<string, Metric>).map(([id, m]) => {
  const [value, old] = [m.value(now.value ?? nothing), m.value(before.value)]
  const change = old ? value / old - 1 : 0
  const same = Math.abs(change) < 0.005
  return {
    id, title: m.title, value: show(m.type, value), up: change > 0,
    change: !old || same ? '' : `${Math.abs(change) >= 10 ? '>999' : Math.abs(change * 100).toFixed(0)}%`,
    tone: !m.more || same ? '' : (change > 0) === (m.more === 'better') ? 'good' : 'bad',
  }
}))

const series = computed<Series[]>(() => {
  const m = shown.value
  const ranked = [...(rows.value ?? [])].sort((a, b) => (m.adds ? m.value(b) - m.value(a) : b.requests - a.requests)).filter((r) => !m.adds || m.value(r))
  // Lines get hard to tell apart sooner than stacked columns.
  const names = ranked.slice(0, m.adds ? 5 : 4).map((r) => r.name)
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

/** The one in green: whichever someone picked, or else the largest. */
const picked = ref('')
const focus = computed(() => series.value.find((s) => s.name === picked.value)?.name ?? rankedFirst.value)
const rankedFirst = computed(() => series.value.filter((s) => s.name !== ' others').sort((a, b) => sum(b) - sum(a))[0]?.name ?? '')
const sum = (s: Series) => s.values.reduce<number>((total, v) => total + (v ?? 0), 0)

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

const chartName = computed(() => `${shown.value.title} by ${groups.value[by.value]!.toLowerCase()}`)
const gridName = computed(() => `${piece.value ? 'Tokens' : 'Usage'} by ${groups.value[by.value]!.toLowerCase()}`)
const worth = (u?: Usage) => (!u ? 0 : piece.value ? tokens(u) : u.cost_nanousd + u.seat_value_nanousd)
const all = computed(() => (rows.value ?? []).reduce((sum, r) => sum + worth(r), 0))
const columns = computed<Column<Named>[]>(() => [
  { id: 'name', title: groups.value[by.value]!, value: (r) => label(r.name), width: 200 },
  { id: 'share', title: piece.value ? 'Share' : 'Share of cost', type: 'percent', value: (r) => (all.value ? worth(r) / all.value : 0), width: 140 },
  ...usageColumns<Named>((r) => r, piece.value ? ['tokens'] : ['cost', 'seats', 'requests', 'errors', 'tokens', 'slowest']).filter((c) => !piece.value || c.id === 'tokens'),
  { id: 'change', title: piece.value ? 'Change' : 'Change in cost', type: 'change', width: 130, value: (r) => { const old = worth(earlier.value.get(r.name)); return old ? worth(r) / old - 1 : null } },
])
/** Opens the requests behind a row, with the same filters. */
const drill = (row: Named) => piece.value || filters.set({ [by.value]: [row.name], by: by.value === 'model' ? 'user' : 'model' })
</script>

<template>
  <div class="head">
    <h1>Overview</h1>
    <div class="actions"><Views name="Overview" :grid="gridName" /><Period /></div>
  </div>
  <FilterBar :fields="fields" placeholder="Search usage" column class="filters" />

  <div :class="{ loading }">
    <section class="panel readings">
      <div class="register" role="group" aria-label="What the chart shows">
        <button v-for="r in readings" :key="r.id" type="button" :aria-pressed="metric === r.id" @click="filters.set({ show: r.id })">
          <span>{{ r.title }}</span><strong>{{ r.value }}</strong>
          <small :class="r.tone"><template v-if="r.change"><ArrowUp v-if="r.up" :size="12" aria-label="Up" /><ArrowDown v-else :size="12" aria-label="Down" />{{ r.change }}</template></small>
        </button>
        <p class="faint small">Changes are against the {{ period.days === 1 ? 'day' : `${period.days} days` }} before.</p>
      </div>
      <div class="chart">
        <header>
          <h2>{{ chartName }}</h2>
          <label>Split by <select :value="by" @change="filters.set({ by: ($event.target as HTMLSelectElement).value })"><option v-for="(title, id) in groups" :key="id" :value="id">{{ title }}</option></select></label>
          <div v-if="steps.length > 1" class="tabs" role="group" aria-label="Step"><button v-for="s in steps" :key="s" type="button" :aria-pressed="step === s" @click="filters.set({ step: s })">{{ s[0]!.toUpperCase() + s.slice(1) }}</button></div>
          <div class="tabs" role="group" aria-label="Show as">
            <button type="button" :aria-pressed="!table" title="Chart" aria-label="Chart" @click="filters.set({ as: undefined })"><ChartColumn :size="14" /></button>
            <button type="button" :aria-pressed="table" title="Table" aria-label="Table" @click="filters.set({ as: 'table' })"><Table2 :size="14" /></button>
          </div>
        </header>
        <Grid v-if="table" :key="chartName" :name="chartName" outside :columns="momentColumns" :rows="moments" :id="(m) => m.at" sort="-at" @refresh="refresh">
          <template #cell-at="{ row }">{{ bucketTitle(row.at, step, true) }}</template>
        </Grid>
        <Chart
          v-else
          :series="series" :stacked="shown.adds" :focus="focus" :format="(n) => show(shown.type, n)" :label="chartName"
          :titles="times.map((t) => bucketTitle(t, step))" :long-titles="times.map((t) => bucketTitle(t, step, true))" @focus="picked = $event" @zoom="zoom"
        />
        <p v-if="now?.unpriced" class="quiet small">{{ count(now.unpriced) }} {{ now.unpriced === 1 ? 'request has' : 'requests have' }} no known price and {{ now.unpriced === 1 ? 'is' : 'are' }} not in the cost.</p>
      </div>
    </section>

    <Grid :key="by" :name="gridName" outside :columns="columns" :rows="rows" :id="(r) => r.name" :sort="piece ? '-tokens' : '-cost'" :opens="!piece" @open="drill" @refresh="refresh">
      <template #cell-share="{ row }"><span class="meter"><i :style="{ width: `${all ? (worth(row) / all) * 100 : 0}%` }" /></span><span class="percent">{{ all ? ((worth(row) / all) * 100).toFixed(0) : 0 }}%</span></template>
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
.readings { display: grid; grid-template-columns: 292px minmax(0, 1fr); margin-bottom: 16px; }
.register { display: flex; flex-direction: column; padding: 8px; border-right: 1px solid var(--line); }
.register button { display: grid; grid-template-columns: 1fr auto 52px; align-items: center; min-height: 34px; padding: 0 8px; border: 0; border-radius: var(--radius-s); background: none; color: var(--ink-2); font-variant-numeric: tabular-nums; text-align: left; cursor: pointer; transition: background var(--ease); }
.register button:hover { background: var(--fill); }
.register [aria-pressed='true'] { background: var(--fill-2); color: var(--ink); font-weight: 500; }
.register strong { color: var(--ink); font-size: 14px; font-weight: 600; }
.register small { display: flex; align-items: center; justify-content: end; gap: 1px; font-size: 12px; font-weight: 400; }
.register p { margin-top: auto; padding: 8px 8px 4px; }
.chart { display: flex; flex-direction: column; min-width: 0; padding: 12px 16px 16px; }
header { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; margin-bottom: 12px; }
header h2 { margin-right: auto; }
header label { display: flex; align-items: center; gap: 8px; color: var(--ink-2); white-space: nowrap; }
.chart > p { margin-top: 8px; }
.chart :deep(.grid) { margin: 0 -16px -16px; border-width: 1px 0 0; border-radius: 0; }
.chart :deep(.grid h2) { display: none; }
.chart :deep(.frame) { max-height: 280px; }
.meter { display: inline-block; width: 61px; vertical-align: middle; }
.percent { display: inline-block; width: 44px; }
@media (max-width: 1100px) {
  .readings { grid-template-columns: minmax(0, 1fr); }
  .register { display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: 0 16px; border-right: 0; border-bottom: 1px solid var(--line); }
}
</style>
