<script setup lang="ts" generic="R">
import { ArrowDown, ArrowUp, ChevronLeft, ChevronRight, Columns3, Download, GripVertical, Pin, RotateCw } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import { isoDay, useFilters } from '../filters'
import { compare, csv, isNumber, show, xlsx, type Column, type Field, type Option } from '../grid'
import { attempt, notify, state, type Arrangement } from '../state'
import FilterBar from './FilterBar.vue'
import Menu from './Menu.vue'
import Views from './Views.vue'

interface Page { sort: string; limit: number; offset: number; before?: Date }

const props = defineProps<{
  /** Under this name, people keep their columns and views. It also names exported files. */
  name: string
  columns: Column<R>[]
  id: (row: R) => string | number
  sort: string
  /** Either every row, or a way to load a page of them and how many there are. */
  rows?: R[]
  load?: (page: Page) => Promise<R[]>
  count?: number
  totals?: Record<string, number>
  /** Filters for rows that are loaded in pages. */
  fields?: Field[]
  selectable?: boolean
  opens?: boolean
  /** The row whose details are open. */
  current?: string | number
  /** The page itself filters the rows and keeps the views. */
  outside?: boolean
  /** Just the table. */
  plain?: boolean
}>()
const emit = defineEmits<{ open: [row: R]; refresh: [] }>()
defineSlots<{
  [cell: `cell-${string}`]: (p: { row: R }) => unknown
  selected(p: { rows: R[]; clear: () => void }): unknown
  tools(): unknown
  empty(): unknown
}>()

const filters = useFilters()
const arrangement = computed<Arrangement>(() => state.preferences.grids?.[props.name] ?? {})
function arrange(change: Arrangement) {
  const grids = (state.preferences.grids ??= {})
  grids[props.name] = { ...arrangement.value, ...change }
}
const arrangeColumn = (id: string, change: NonNullable<Arrangement['columns']>[string]) =>
  arrange({ columns: { ...arrangement.value.columns, [id]: { ...arrangement.value.columns?.[id], ...change } } })
const own = (id: string) => arrangement.value.columns?.[id] ?? {}

// Columns
const ordered = computed(() => {
  const order = arrangement.value.order ?? []
  // Columns added since the order was saved stay next to their usual neighbour.
  const place = (c: Column<R>) => {
    const i = order.indexOf(c.id)
    if (i >= 0) return i
    const before = props.columns.slice(0, props.columns.indexOf(c)).reverse().find((b) => order.includes(b.id))
    return before ? order.indexOf(before.id) + 0.5 : -1
  }
  return [...props.columns].sort((a, b) => place(a) - place(b))
})
const isShown = (c: Column<R>) => own(c.id).shown ?? !c.hidden
const visible = computed(() => {
  const list = ordered.value.filter(isShown)
  return [...list.filter((c) => own(c.id).pinned), ...list.filter((c) => !own(c.id).pinned)]
})
function move(id: string, to: string) {
  if (id === to) return
  const ids = ordered.value.map((c) => c.id)
  const [from, target] = [ids.indexOf(id), ids.indexOf(to)]
  ids.splice(target, 0, ...ids.splice(from, 1))
  arrange({ order: ids })
}
const dragged = ref('')
const over = ref('')
/** Drags a column to the place of another one, in the table or in the list of columns. */
function drag(start: PointerEvent, id: string) {
  if (start.button || props.plain) return
  const watching = new AbortController()
  const { signal } = watching
  addEventListener('pointermove', (e) => {
    if (!dragged.value && Math.hypot(e.clientX - start.clientX, e.clientY - start.clientY) < 6) return
    dragged.value = id
    over.value = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>('[data-column]')?.dataset.column ?? ''
  }, { signal })
  const finish = (e: Event) => {
    watching.abort()
    if (!dragged.value) return
    if (e.type === 'pointerup' && over.value) move(id, over.value)
    dragged.value = over.value = ''
    // Letting go is not a click.
    const ignore = (click: Event) => { click.preventDefault(); click.stopPropagation() }
    addEventListener('click', ignore, { capture: true, once: true })
    setTimeout(() => removeEventListener('click', ignore, true))
  }
  addEventListener('pointerup', finish, { signal })
  addEventListener('pointercancel', finish, { signal })
}
/** Marks the side on which the dragged column will land. */
const landing = (c: Column<R>) => {
  if (!dragged.value || over.value !== c.id || dragged.value === c.id) return ''
  const ids = ordered.value.map((x) => x.id)
  return ids.indexOf(dragged.value) < ids.indexOf(c.id) ? 'after' : 'before'
}

// Text columns share the space that is left, until someone sets a width.
const frame = ref<HTMLElement>()
const room = ref(0)
const observer = new ResizeObserver(([entry]) => (room.value = entry!.contentRect.width))
onMounted(() => observer.observe(frame.value!))
onUnmounted(() => observer.disconnect())
const CHECK = 40
const widths = computed(() => {
  const base = visible.value.map((c) => own(c.id).width ?? c.width ?? 140)
  const free = room.value - base.reduce((a, b) => a + b, 0) - (props.selectable ? CHECK : 0)
  const texts = visible.value.map((c) => !isNumber(c) && c.type !== 'date' && c.title !== '')
  const stretch = texts.includes(true) ? texts : texts.map(() => true)
  const share = base.reduce((sum, w, i) => sum + (stretch[i] ? w : 0), 0)
  if (free <= 0 || !share || visible.value.some((c) => own(c.id).width)) return base
  return base.map((w, i) => (stretch[i] ? w + (free * w) / share : w))
})
const tableWidth = computed(() => widths.value.reduce((a, b) => a + b, props.selectable ? CHECK : 0))
const pin = (i: number) =>
  own(visible.value[i]!.id).pinned ? { left: `${widths.value.slice(0, i).reduce((a, b) => a + b, props.selectable ? CHECK : 0)}px` } : undefined
function resize(e: PointerEvent, i: number) {
  const start = e.clientX
  const all = visible.value.map((c, n) => [c.id, widths.value[n]!] as const)
  const set = (extra: number) => {
    const columns = { ...arrangement.value.columns }
    all.forEach(([id, w], n) => (columns[id] = { ...columns[id], width: Math.round(Math.max(56, n === i ? w + extra : w)) }))
    arrange({ columns })
  }
  const handle = e.currentTarget as HTMLElement
  handle.setPointerCapture(e.pointerId)
  handle.onpointermove = (m) => set(m.clientX - start)
  handle.onpointerup = () => (handle.onpointermove = null)
}

// Rows
const sort = computed(() => arrangement.value.sort ?? props.sort)
const sortBy = (c: Column<R>) => {
  const first = isNumber(c) || c.type === 'date' ? `-${c.id}` : c.id
  arrange({ sort: sort.value === first ? (first[0] === '-' ? c.id : `-${c.id}`) : first })
  page.value = 0
}
const text = (c: Column<R>, row: R) => String(c.value(row) ?? '(none)')
const localFields = computed<Field[]>(() =>
  props.columns.filter((c) => c.filter).map((c) => ({
    id: c.id, title: c.title,
    options: () => {
      const found = new Map<string, number>()
      for (const row of props.rows ?? []) found.set(text(c, row), (found.get(text(c, row)) ?? 0) + 1)
      return [...found].map(([value, count]): Option => ({ value, count })).sort((a, b) => b.count! - a.count!)
    },
  })))
const matching = computed(() => {
  if (props.plain || props.outside || props.fields) return props.rows ?? []
  const search = filters.one('search').toLowerCase()
  const chosen = props.columns.filter((c) => c.filter && filters.all(c.id).length)
  return (props.rows ?? []).filter((row) =>
    chosen.every((c) => filters.all(c.id).includes(text(c, row)))
    && (!search || props.columns.some((c) => String(c.value(row) ?? '').toLowerCase().includes(search))))
})
const sorted = computed(() => {
  const down = sort.value[0] === '-'
  const column = props.columns.find((c) => c.id === sort.value.replace('-', ''))
  if (props.load || !column) return matching.value
  return [...matching.value].sort((a, b) => {
    const [x, y] = [column.value(a), column.value(b)]
    // Empty values come last either way.
    if (x === null || y === null) return Number(x === null) - Number(y === null)
    return compare(x, y) * (down ? -1 : 1)
  })
})

const page = ref(0)
const size = computed(() => arrangement.value.size ?? 50)
const total = computed(() => (props.load ? props.count ?? 0 : sorted.value.length))
const loaded = shallowRef<R[]>()
const busy = ref(false)
async function refresh(quietly = false) {
  if (!props.load) return
  busy.value = !quietly
  const load = props.load
  await attempt(async () => {
    const rows = await load({ sort: sort.value, limit: size.value, offset: page.value * size.value })
    if (load === props.load) loaded.value = rows
  })
  busy.value = false
}
watch(() => props.load ?? [filters.one('search'), props.columns.map((c) => filters.all(c.id)).join()].join(), () => (page.value = 0))
watch([() => props.load, sort, size, page], () => refresh(), { immediate: true })
defineExpose({ refresh, page, sort })
const rows = computed(() => (props.load ? loaded.value : props.rows && sorted.value.slice(page.value * size.value, (page.value + 1) * size.value)))

const sums = computed<Record<string, number>>(() => {
  if (props.load) return props.totals ?? {}
  const totals = props.columns.filter((c) => c.total)
  return Object.fromEntries(totals.map((c) => [c.id, matching.value.reduce((sum, row) => sum + Number(c.value(row) ?? 0), 0)]))
})
const hasSums = computed(() => total.value > 1 && visible.value.some((c) => c.id in sums.value))

// Selection
const picked = ref(new Set<string | number>())
const pickedRows = computed(() => (props.rows ?? []).filter((row) => picked.value.has(props.id(row))))
const allPicked = computed(() => !!rows.value?.length && rows.value.every((row) => picked.value.has(props.id(row))))
const pickAll = () => (picked.value = allPicked.value ? new Set() : new Set(sorted.value.map(props.id)))
const pickOne = (id: string | number) => picked.value.delete(id) || picked.value.add(id)

// Exports have every matching row, with the columns as they are on the screen.
async function* everything(): AsyncGenerator<R[]> {
  if (!props.load) return yield pickedRows.value.length ? sorted.value.filter((r) => picked.value.has(props.id(r))) : sorted.value
  const before = new Date()
  for (let offset = 0; ; offset += 10_000) {
    const rows = await props.load({ sort: sort.value, limit: 10_000, offset, before })
    yield rows
    if (rows.length < 10_000) return
    notify(`Exported ${(offset + 10_000).toLocaleString('en-US')} rows so far…`, 0)
  }
}
const save = (kind: 'xlsx' | 'csv') => attempt(async () => {
  const columns = visible.value.filter((c) => c.title)
  const file = kind === 'csv' ? await csv(columns, everything()) : await xlsx(props.name, columns, everything())
  const link = document.createElement('a')
  link.href = URL.createObjectURL(file)
  link.download = `${props.name} ${isoDay(new Date())}.${kind}`
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000)
  notify(`Saved ${link.download}`)
})
</script>

<template>
  <div class="grid panel" :class="{ roomy: state.preferences.roomy, busy, narrow: room < 760 }">
    <div v-if="!plain" class="tools">
      <template v-if="picked.size && $slots.selected">
        <strong>{{ picked.size.toLocaleString('en-US') }} selected</strong>
        <slot name="selected" :rows="pickedRows" :clear="() => picked.clear()" />
        <button type="button" class="link" @click="picked.clear()">Clear</button>
      </template>
      <h2 v-else-if="outside">{{ name }}</h2>
      <FilterBar v-else :fields="fields ?? localFields" :column="!!fields" :placeholder="`Search ${name.toLowerCase()}`" />
      <div class="right">
        <slot name="tools" />
        <Views v-if="!outside" :name="name" />
        <Menu title="Columns" right>
          <template #button><Columns3 :size="15" />Columns</template>
          <p class="hint">Drag to reorder. Drag a column's edge in the table to resize it.</p>
          <div v-for="c in ordered.filter((c) => c.title)" :key="c.id" class="item column" :class="[landing(c), { dragged: dragged === c.id }]" :data-column="c.id" @pointerdown="drag($event, c.id)">
            <GripVertical :size="14" class="faint grip" />
            <label><input type="checkbox" :checked="isShown(c)" :disabled="isShown(c) && visible.length === 1" @change="arrangeColumn(c.id, { shown: !isShown(c) })" />{{ c.title }}</label>
            <button type="button" class="icon" :aria-pressed="!!own(c.id).pinned" :title="own(c.id).pinned ? 'Unpin' : 'Pin to the left'" :aria-label="`Pin ${c.title}`" @click="arrangeColumn(c.id, { pinned: !own(c.id).pinned })"><Pin :size="14" /></button>
            <button type="button" class="icon" :aria-label="`Move ${c.title} up`" title="Move up" :disabled="c === ordered[0]" @click="move(c.id, ordered[ordered.indexOf(c) - 1]!.id)"><ArrowUp :size="14" /></button>
          </div>
          <div class="foot">
            <label><input type="checkbox" :checked="!state.preferences.roomy" @change="state.preferences.roomy = !state.preferences.roomy" />Compact rows</label>
            <button type="button" class="link" @click="arrange({ order: undefined, columns: undefined, sort: undefined })">Reset</button>
          </div>
        </Menu>
        <Menu title="Export" right>
          <template #button><Download :size="15" />Export</template>
          <template #default="{ close }">
            <p class="hint">{{ (picked.size || total).toLocaleString('en-US') }} {{ picked.size ? 'selected' : 'matching' }} rows, with the columns you see.</p>
            <button type="button" class="item" @click="close(); save('xlsx')"><span>Excel</span><small>.xlsx</small></button>
            <button type="button" class="item" @click="close(); save('csv')"><span>CSV</span><small>.csv</small></button>
          </template>
        </Menu>
        <button type="button" class="button square" aria-label="Refresh" title="Refresh" @click="emit('refresh'); refresh()"><RotateCw :size="15" /></button>
      </div>
    </div>

    <div ref="frame" class="frame">
      <table :style="{ width: `${tableWidth}px` }">
        <colgroup><col v-if="selectable" :style="{ width: `${CHECK}px` }" /><col v-for="(c, i) in visible" :key="c.id" :style="{ width: `${widths[i]}px` }" /></colgroup>
        <thead>
          <tr>
            <th v-if="selectable" class="check pinned" style="left: 0"><input type="checkbox" :checked="allPicked" aria-label="Select all" @change="pickAll" /></th>
            <th
              v-for="(c, i) in visible" :key="c.id" :class="[landing(c), { end: !c.title, number: isNumber(c), pinned: own(c.id).pinned, dragged: dragged === c.id }]" :style="pin(i)" :data-column="c.title ? c.id : undefined"
              :aria-sort="sort === c.id ? 'ascending' : sort === `-${c.id}` ? 'descending' : undefined"
              @pointerdown="c.title && drag($event, c.id)"
            >
              <button v-if="c.title" type="button" @click="sortBy(c)">
                <span>{{ c.title }}</span><ArrowUp v-if="sort === c.id" :size="13" /><ArrowDown v-else-if="sort === `-${c.id}`" :size="13" />
              </button>
              <i v-if="c.title" class="edge" @pointerdown.stop.prevent="resize($event, i)" @dblclick="arrangeColumn(c.id, { width: undefined })" />
            </th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="row in rows" :key="id(row)" :class="{ opens, on: picked.has(id(row)) || current === id(row) }" :aria-current="current === id(row) || undefined" :tabindex="opens ? 0 : undefined" @click="opens && emit('open', row)" @keydown.enter.self="opens && emit('open', row)">
            <td v-if="selectable" class="check pinned" style="left: 0" @click.stop><input type="checkbox" :checked="picked.has(id(row))" aria-label="Select" @change="pickOne(id(row))" /></td>
            <td v-for="(c, i) in visible" :key="c.id" :class="{ number: isNumber(c), pinned: own(c.id).pinned, end: !c.title }" :style="pin(i)" :title="c.title ? show(c.type, c.value(row)) : undefined">
              <slot :name="`cell-${c.id}`" :row="row">{{ show(c.type, c.value(row)) }}</slot>
            </td>
          </tr>
        </tbody>
        <tfoot v-if="hasSums">
          <tr>
            <td v-if="selectable" class="check pinned" style="left: 0" />
            <td v-for="(c, i) in visible" :key="c.id" :class="{ number: isNumber(c), pinned: own(c.id).pinned }" :style="pin(i)">{{ c.id in sums ? show(c.type, sums[c.id]!) : i === 0 ? 'Total' : '' }}</td>
          </tr>
        </tfoot>
      </table>
      <div v-if="rows && !rows.length" class="empty"><slot name="empty">Nothing matches these filters.</slot></div>
      <div v-else-if="!rows" class="empty">Loading…</div>
    </div>

    <div v-if="!plain && total" class="pages">
      <span>{{ (page * size + 1).toLocaleString('en-US') }}–{{ Math.min((page + 1) * size, total).toLocaleString('en-US') }} of {{ total.toLocaleString('en-US') }}</span>
      <label>Rows <select :value="size" @change="arrange({ size: +($event.target as HTMLSelectElement).value }); page = 0"><option v-for="n in [25, 50, 100, 250]" :key="n">{{ n }}</option></select></label>
      <button type="button" class="button square" aria-label="Previous page" :disabled="!page" @click="page--"><ChevronLeft :size="15" /></button>
      <button type="button" class="button square" aria-label="Next page" :disabled="(page + 1) * size >= total" @click="page++"><ChevronRight :size="15" /></button>
    </div>
  </div>
</template>

<style scoped>
.tools { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 12px; border-bottom: 1px solid var(--line); }
.tools .right { display: flex; flex-wrap: wrap; gap: 8px; margin-left: auto; }
.frame { overflow: auto; }
table { table-layout: fixed; border-collapse: separate; border-spacing: 0; }
th, td { height: 34px; padding: 0 12px; border-bottom: 1px solid var(--line); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; background: var(--surface); }
.roomy td { height: 46px; }
tbody tr:last-child td { border-bottom: 0; }
th { position: sticky; z-index: 2; top: 0; padding: 0; color: var(--ink-2); font-size: 12px; font-weight: 500; text-align: left; }
th button { display: flex; align-items: center; gap: 4px; width: 100%; height: 100%; padding: 0 12px; border: 0; background: none; font-weight: 500; text-align: left; cursor: pointer; user-select: none; }
th button span { overflow: hidden; text-overflow: ellipsis; }
th button:hover, th[aria-sort] { color: var(--ink); }
th.number button { justify-content: flex-end; }
th.before { box-shadow: inset 2px 0 var(--accent); }
th.after { box-shadow: inset -2px 0 var(--accent); }
th.dragged button, .column.dragged { opacity: 0.45; }
.edge { position: absolute; top: 8px; right: 0; bottom: 8px; width: 9px; border-right: 1px solid #0000; cursor: col-resize; touch-action: none; }
th:hover .edge { border-color: var(--line-2); }
.edge:hover { border-right: 2px solid var(--accent); }
.pinned { position: sticky; z-index: 1; }
th.pinned, th.end { z-index: 3; }
td.pinned:not(.check), th.pinned:not(.check) { box-shadow: 1px 0 var(--line); }
.check { padding: 0 0 0 12px; }
.number { text-align: right; font-variant-numeric: tabular-nums; }
.end { position: sticky; right: 0; text-align: right; box-shadow: -1px 0 var(--line); }
td :deep(code) { font: inherit; }
td :deep(a) { color: inherit; }
td :deep(.link) { color: var(--ink-2); font-weight: 500; }
tr:hover td :deep(.link), td :deep(.link:focus-visible) { color: var(--ink); }
.opens { cursor: pointer; }
tbody tr:hover td { background: var(--fill); }
tbody tr.on td { background: var(--fill-2); }
tfoot td { position: sticky; z-index: 2; bottom: 0; border-top: 1px solid var(--line-2); border-bottom: 0; font-weight: 600; }
.busy tbody { opacity: 0.55; }
.pages { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 8px 12px; border-top: 1px solid var(--line); color: var(--ink-2); font-variant-numeric: tabular-nums; }
.pages label { display: flex; align-items: center; gap: 6px; margin-left: auto; }
.pages select { width: 72px; }
.hint { padding: 6px 8px 8px; max-width: 280px; color: var(--ink-2); font-size: 12px; }
.column { padding: 0 4px; gap: 4px; cursor: grab; user-select: none; }
.column.before { box-shadow: inset 0 2px var(--accent); }
.column.after { box-shadow: inset 0 -2px var(--accent); }
.grip { touch-action: none; }
/* The icons say enough. */
.narrow .tools .right :deep(.menu > .button) { width: 32px; padding: 0; gap: 0; font-size: 0; }
@media (max-width: 720px) {
  .tools > .bar { flex: 1 1 100%; }
  .narrow .tools .right :deep(.menu > .button) { width: 44px; }
}
.column label { display: flex; flex: 1; align-items: center; gap: 8px; min-height: 32px; cursor: pointer; }
.foot { position: sticky; bottom: -6px; background: var(--surface); display: flex; justify-content: space-between; gap: 16px; margin-top: 6px; padding: 10px 8px 6px; border-top: 1px solid var(--line); }
.foot label { display: flex; align-items: center; gap: 8px; }
</style>
