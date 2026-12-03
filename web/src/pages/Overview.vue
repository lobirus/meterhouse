<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { api, type Day, type Named, type Usage } from '../api'
import { count, money } from '../format'
import { attempt, state } from '../state'
import Columns from '../ui/Columns.vue'

const range = ref(30)
const days = ref<Day[]>()
const tables = ref<{ title: string; rows: Named[] }[]>([])
const loading = ref(false)

/** Midnight, so that the totals and the days add up. */
function since(daysAgo: number) {
  const date = new Date()
  date.setHours(0, 0, 0, 0)
  date.setDate(date.getDate() - daysAgo + 1)
  return encodeURIComponent(date.toISOString())
}

watch(range, (length) => attempt(async () => {
  loading.value = true
  const by = [['Models', 'model'], ['Projects', 'project'], ...(state.me?.role === 'admin' ? [['People', 'user']] : [])]
  const zone = encodeURIComponent(Intl.DateTimeFormat().resolvedOptions().timeZone)
  // Twice the period, to compare it with the one before.
  const [all, ...groups] = await Promise.all([
    api<Day[]>(`days?from=${since(length * 2)}&zone=${zone}`),
    ...by.map(([, name]) => api<Named[]>(`usage?by=${name}&from=${since(length)}`)),
  ])
  if (length !== range.value) return
  days.value = all
  tables.value = groups.map((rows, i) => ({ title: by[i]![0]!, rows: rows.sort((a, b) => worth(b) - worth(a) || b.requests - a.requests) }))
}).finally(() => (loading.value = false)), { immediate: true })

const worth = (u: Usage) => u.cost_nanousd + u.seat_value_nanousd
const tokens = (u: Usage) => u.input_tokens + u.cached_tokens + u.output_tokens
const metrics = {
  cost: { title: 'Cost', value: (u: Usage) => u.cost_nanousd, format: money },
  seats: { title: 'Subscription value', value: (u: Usage) => u.seat_value_nanousd, format: money },
  requests: { title: 'Requests', value: (u: Usage) => u.requests, format: count },
  tokens: { title: 'Tokens', value: tokens, format: count },
}
type Metric = keyof typeof metrics
const metric = ref<Metric>('requests')
const shown = computed(() => metrics[metric.value])

const now = computed(() => days.value?.slice(-range.value) ?? [])
const before = computed(() => days.value?.slice(0, -range.value) ?? [])
const sum = (rows: Day[], m: Metric) => rows.reduce((total, d) => total + metrics[m].value(d), 0)
const unpriced = computed(() => now.value.reduce((total, d) => total + d.unpriced, 0))

function change(m: Metric) {
  const [a, b] = [sum(before.value, m), sum(now.value, m)]
  if (!a) return `${metrics[m].format(0)} in the ${range.value} days before`
  const percent = Math.round((b / a - 1) * 100)
  return `${percent > 0 ? '+' : percent < 0 ? '−' : ''}${count(Math.abs(percent))}% on the ${range.value} days before`
}
</script>

<template>
  <div class="head">
    <h1>Overview</h1>
    <div class="tabs" aria-label="Period">
      <button v-for="n in [7, 30, 90]" :key="n" :aria-pressed="range === n" @click="range = n">{{ n }} days</button>
    </div>
  </div>

  <div v-if="days" :class="{ loading }">
    <div v-if="!now.some((d) => d.requests) && !before.some((d) => d.requests)" class="panel empty">
      <h2>No requests yet</h2>
      <p>Connect an app with a Meterhouse key, and its usage shows up here.</p>
      <RouterLink class="button main" to="/start">Get started</RouterLink>
    </div>
    <template v-else>
      <div class="panel chart">
        <div class="figures">
          <button v-for="(m, name) in metrics" :key="name" :aria-pressed="metric === name" @click="metric = name">
            <span>{{ m.title }}</span>
            <strong>{{ m.format(sum(now, name)) }}</strong>
            <small>{{ change(name) }}</small>
          </button>
        </div>
        <Columns :title="shown.title" :format="shown.format" :rows="now.map((d) => ({ day: d.day, value: shown.value(d) }))" />
      </div>
      <p v-if="unpriced" class="note quiet small">{{ count(unpriced) }} {{ unpriced === 1 ? 'request has' : 'requests have' }} no known price, so the cost leaves {{ unpriced === 1 ? 'it' : 'them' }} out.</p>

      <div class="tables">
        <section v-for="t in tables" :key="t.title" class="section">
          <h2>{{ t.title }}</h2>
          <div class="panel scroll">
            <table>
              <thead><tr><th>Name</th><th class="number">Cost</th><th class="number">Subscription value</th><th class="number">Requests</th><th class="number">Tokens</th></tr></thead>
              <tbody>
                <tr v-for="r in t.rows.slice(0, 8)" :key="r.name">
                  <td class="name">{{ r.name === '(none)' ? 'No project' : r.name }}</td>
                  <td class="number">{{ money(r.cost_nanousd) }}</td>
                  <td class="number">{{ money(r.seat_value_nanousd) }}</td>
                  <td class="number">{{ count(r.requests) }}</td>
                  <td class="number">{{ count(tokens(r)) }}</td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </div>
    </template>
  </div>
</template>

<style scoped>
.loading { opacity: 0.6; }
.chart { padding-bottom: 20px; }
.chart figure { padding: 12px 20px 0; }
.figures { display: grid; grid-template-columns: repeat(4, 1fr); border-bottom: 1px solid var(--line); }
.figures button { display: grid; gap: 2px; padding: 16px 20px; border: 0; border-bottom: 2px solid transparent; background: none; text-align: left; cursor: pointer; }
.figures button + button { border-left: 1px solid var(--line); }
.figures button[aria-pressed='true'] { border-bottom-color: var(--accent); }
.figures span { color: var(--ink-2); font-weight: 500; }
.figures strong { font-size: 26px; font-weight: 600; line-height: 1.25; letter-spacing: -0.015em; }
.figures small { color: var(--ink-2); font-size: 13px; }
.note { margin-top: 10px; }
.name { overflow-wrap: anywhere; min-width: 160px; }
@media (max-width: 860px) {
  .figures { grid-template-columns: 1fr 1fr; }
  .figures button { padding: 12px 16px; }
  .figures button:nth-child(3) { border-left: 0; }
  .figures strong { font-size: 21px; }
  .chart figure { padding: 12px 14px 0; }
}
</style>
