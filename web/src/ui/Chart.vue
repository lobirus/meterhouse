<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'

export interface Series { name: string; title: string; colour: string; values: (number | null)[] }
const props = defineProps<{ series: Series[]; titles: string[]; longTitles: string[]; stacked: boolean; format: (n: number) => string; label: string }>()
/** Dragging across the chart picks a part of the period. */
const emit = defineEmits<{ zoom: [first: number, last: number] }>()

const HEIGHT = 260
const BOTTOM = 26
const LEFT = 64
const frame = ref<HTMLElement>()
const width = ref(800)
const observer = new ResizeObserver(([entry]) => (width.value = entry!.contentRect.width))
onMounted(() => observer.observe(frame.value!))
onUnmounted(() => observer.disconnect())

const hidden = ref(new Set<string>())
const shown = computed(() => props.series.filter((s) => !hidden.value.has(s.name)))
const toggle = (name: string) => hidden.value.delete(name) || hidden.value.add(name)

const sum = (i: number) => shown.value.reduce((total, s) => total + (s.values[i] ?? 0), 0)
/** A round number at or above the largest value. */
const top = computed(() => {
  const max = Math.max(...props.titles.map((_, i) => (props.stacked ? sum(i) : Math.max(...shown.value.map((s) => s.values[i] ?? 0)))), 0)
  if (max <= 0) return 1
  const step = 10 ** Math.floor(Math.log10(max))
  // Half of it is a grid line too, and there is no half request.
  return (step === 1 && props.stacked ? [2, 4, 6, 8, 10] : [1, 1.2, 1.6, 2, 3, 4, 5, 6, 8, 10]).map((n) => n * step).find((n) => n >= max * 0.9999)!
})
const slot = computed(() => (width.value - LEFT) / Math.max(1, props.titles.length))
const bar = computed(() => Math.max(1, Math.min(36, slot.value - Math.max(2, slot.value * 0.25))))
const x = (i: number) => LEFT + (i + 0.5) * slot.value
const y = (v: number) => 10 + (HEIGHT - BOTTOM - 10) * (1 - v / top.value)
const every = computed(() => Math.ceil(props.titles.length / Math.max(2, Math.floor((width.value - LEFT) / 72))))

const columns = computed(() => props.titles.map((_, i) => {
  let below = 0
  const parts = shown.value.filter((s) => s.values[i]).map((s) => {
    const part = { colour: s.colour, bottom: y(below), top: y((below += s.values[i]!)) }
    return part
  })
  // A thin gap separates neighbours, and the end of the column is rounded.
  return parts.map((p, n) => {
    const [l, r] = [x(i) - bar.value / 2, x(i) + bar.value / 2]
    const low = n ? Math.max(p.top, p.bottom - 2) : p.bottom
    const round = n === parts.length - 1 ? Math.min(3, bar.value / 2, low - p.top) : 0
    return { colour: p.colour, d: `M${l} ${low}V${p.top + round}q0 ${-round} ${round} ${-round}H${r - round}q${round} 0 ${round} ${round}V${low}Z` }
  })
}))
// Lines stop where there is no value. A value on its own is a dot.
const line = (s: Series) => s.values.map((v, i) => (v === null ? '' : `${(s.values[i - 1] ?? null) === null ? 'M' : 'L'}${x(i)} ${y(v)}`)).join('')
const alone = (s: Series) => s.values.flatMap((v, i) => (v !== null && (s.values[i - 1] ?? null) === null && (s.values[i + 1] ?? null) === null ? [{ x: x(i), y: y(v) }] : []))

const at = ref<number>()
const from = ref<number>()
function point(e: PointerEvent) {
  const i = Math.floor((e.offsetX - LEFT) / slot.value)
  at.value = i >= 0 && i < props.titles.length ? i : undefined
}
function finish() {
  if (from.value !== undefined && at.value !== undefined && from.value !== at.value)
    emit('zoom', Math.min(from.value, at.value), Math.max(from.value, at.value))
  from.value = undefined
}
const picked = computed(() => {
  if (at.value === undefined) return
  const start = from.value ?? at.value
  return { x: LEFT + Math.min(start, at.value) * slot.value, width: (Math.abs(at.value - start) + 1) * slot.value }
})
const tip = computed(() => at.value === undefined ? [] : shown.value.map((s) => ({ ...s, value: s.values[at.value!] ?? null })).filter((s) => s.value !== null && (s.value || !props.stacked || shown.value.length === 1)).sort((a, b) => b.value! - a.value!))
</script>

<template>
  <figure :aria-label="label">
    <div ref="frame" class="plot" @pointerleave="at = undefined; from = undefined">
      <svg :width="width" :height="HEIGHT" role="img" :aria-label="label" @pointermove="point" @pointerdown="point($event); from = at" @pointerup="finish">
        <g v-for="n in [0, 0.5, 1]" :key="n">
          <line :x1="LEFT" :x2="width" :y1="y(top * n)" :y2="y(top * n)" :class="n ? 'grid' : 'base'" />
          <text :x="LEFT - 10" :y="y(top * n) + 4" text-anchor="end">{{ format(top * n) }}</text>
        </g>
        <template v-for="(t, i) in titles" :key="i"><text v-if="(titles.length - 1 - i) % every === 0" :x="Math.min(x(i), width - 20)" :y="HEIGHT - 6" text-anchor="middle">{{ t }}</text></template>
        <rect v-if="picked" :x="picked.x" :width="picked.width" y="10" :height="HEIGHT - BOTTOM - 10" class="picked" />
        <template v-if="stacked"><g v-for="(parts, i) in columns" :key="i"><path v-for="(p, n) in parts" :key="n" :d="p.d" :fill="p.colour" /></g></template>
        <template v-else>
          <g v-for="s in shown" :key="s.name"><path :d="line(s)" :stroke="s.colour" class="line" /><circle v-for="p in alone(s)" :key="p.x" :cx="p.x" :cy="p.y" r="4" :fill="s.colour" class="dot" /></g>
          <template v-if="at !== undefined"><circle v-for="s in shown.filter((s) => s.values[at!] !== null)" :key="s.name" :cx="x(at)" :cy="y(s.values[at]!)" r="4" :fill="s.colour" class="dot" /></template>
        </template>
      </svg>
      <div v-if="at !== undefined && tip.length" class="tip" :style="x(at) > width / 2 ? { right: `${width - x(at) + slot / 2 + 8}px` } : { left: `${x(at) + slot / 2 + 8}px` }">
        <strong>{{ longTitles[at] }}</strong>
        <div v-for="s in tip" :key="s.name"><i :style="{ background: s.colour }" /><span>{{ s.title }}</span><b>{{ format(s.value!) }}</b></div>
        <div v-if="stacked && tip.length > 1" class="all"><span>Total</span><b>{{ format(sum(at)) }}</b></div>
      </div>
    </div>
    <div v-if="series.length > 1" class="legend">
      <button v-for="s in series" :key="s.name" type="button" :aria-pressed="!hidden.has(s.name)" @click="toggle(s.name)"><i :style="{ background: s.colour }" />{{ s.title }}</button>
    </div>
  </figure>
</template>

<style scoped>
figure { margin: 0; }
.plot { position: relative; }
svg { display: block; touch-action: pan-y; user-select: none; cursor: crosshair; }
text { fill: var(--ink-3); font-size: 11px; font-variant-numeric: tabular-nums; pointer-events: none; }
.grid { stroke: var(--line); }
.base { stroke: var(--line-2); }
.picked { fill: var(--accent); opacity: 0.1; }
path, .dot { pointer-events: none; }
.line { fill: none; stroke-width: 2; stroke-linejoin: round; }
.dot { stroke: var(--surface); stroke-width: 2; }
.tip { position: absolute; z-index: 5; top: 8px; min-width: 180px; max-width: 320px; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); box-shadow: var(--shadow); font-size: 12px; pointer-events: none; }
.tip div { display: flex; align-items: center; gap: 8px; margin-top: 4px; }
.tip span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--ink-2); }
.tip b { margin-left: auto; padding-left: 12px; font-weight: 600; font-variant-numeric: tabular-nums; }
.tip .all { padding-top: 4px; border-top: 1px solid var(--line); }
i { flex: none; width: 10px; height: 10px; border-radius: 2px; }
.legend { display: flex; flex-wrap: wrap; gap: 2px 4px; margin: 8px 0 0 56px; }
.legend button { display: inline-flex; align-items: center; gap: 6px; min-height: 26px; padding: 0 8px; border: 0; border-radius: var(--radius); background: none; color: var(--ink-2); font-size: 12px; cursor: pointer; }
.legend button:hover { background: var(--hover); }
.legend [aria-pressed='false'] { opacity: 0.45; text-decoration: line-through; }
@media (max-width: 720px) { .legend { margin-left: 0; } }
</style>
