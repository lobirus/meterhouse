<script setup lang="ts">
import { computed, ref } from 'vue'
import { day } from '../format'

const props = defineProps<{ rows: { day: string; value: number }[]; title: string; format: (n: number) => string }>()
const hovered = ref<number>()

/** A round number at or above the largest value, so the three grid lines are easy to read. */
const top = computed(() => {
  const max = Math.max(...props.rows.map((r) => r.value))
  if (max <= 0) return 0
  const step = 10 ** Math.floor(Math.log10(max))
  // Half of it is a grid line too, and there is no half request.
  return (step === 1 ? [2, 4, 6, 8, 10] : [1, 2, 3, 4, 5, 6, 8, 10]).map((n) => n * step).find((n) => n >= max)!
})
const every = computed(() => Math.ceil(props.rows.length / 7))
const labelled = (i: number) => (props.rows.length - 1 - i) % every.value === 0
</script>

<template>
  <figure :aria-label="title">
    <div class="plot" @pointerleave="hovered = undefined">
      <div v-for="n in top ? [1, 0.5, 0] : [0]" :key="n" class="grid" :style="{ bottom: `${n * 100}%` }">
        <span>{{ format(top * n) }}</span>
      </div>
      <p v-if="!top" class="none">Nothing in this period</p>
      <div v-for="(row, i) in rows" :key="row.day" class="slot" @pointerenter="hovered = i" @pointerdown="hovered = i">
        <div class="column" :class="{ on: hovered === i }" :style="{ height: top ? `${(row.value / top) * 100}%` : 0 }" />
        <div v-if="hovered === i" class="tip" :class="{ left: i > rows.length / 2 }">
          <strong>{{ format(row.value) }}</strong> {{ day(row.day) }}
        </div>
      </div>
    </div>
    <div class="days" aria-hidden="true">
      <div v-for="(row, i) in rows" :key="row.day"><span v-if="labelled(i)">{{ day(row.day) }}</span></div>
    </div>
    <details>
      <summary>Show as a table</summary>
      <table>
        <thead><tr><th>Day</th><th class="number">{{ title }}</th></tr></thead>
        <tbody>
          <tr v-for="row in [...rows].reverse()" :key="row.day"><td>{{ day(row.day) }}</td><td class="number">{{ format(row.value) }}</td></tr>
        </tbody>
      </table>
    </details>
  </figure>
</template>

<style scoped>
figure { margin: 0; }
.plot { position: relative; display: flex; height: 220px; margin: 12px 0 0 64px; }
.grid { position: absolute; left: 0; right: 0; border-top: 1px solid var(--line); pointer-events: none; }
.grid span { position: absolute; right: 100%; padding-right: 12px; transform: translateY(-50%); color: var(--ink-3); font-size: 12px; white-space: nowrap; font-variant-numeric: tabular-nums; }
.none { position: absolute; inset: 0; display: grid; place-items: center; color: var(--ink-2); }
.slot { position: relative; flex: 1; min-width: 0; display: flex; align-items: end; justify-content: center; padding: 0 1px; }
.column { width: 100%; max-width: 24px; border-radius: 4px 4px 0 0; background: var(--accent); }
.column.on { filter: brightness(1.18); }
.tip { position: absolute; z-index: 1; top: 0; left: 50%; padding: 6px 10px; border-radius: 6px; background: var(--button); color: var(--button-ink); font-size: 13px; white-space: nowrap; pointer-events: none; }
.tip.left { left: auto; right: 50%; }
.days { display: flex; margin: 8px 0 0 64px; color: var(--ink-3); font-size: 12px; }
.days div { flex: 1; min-width: 0; display: flex; justify-content: center; white-space: nowrap; }
details { margin-top: 12px; }
summary { width: fit-content; color: var(--ink-2); font-size: 13px; cursor: pointer; }
details table { max-width: 360px; margin-top: 8px; }
td, th { padding: 6px 12px 6px 0; }
</style>
