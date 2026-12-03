<script setup lang="ts">
import { ListFilter, Search, X } from '@lucide/vue'
import { computed, nextTick, ref } from 'vue'
import { label, useFilters } from '../filters'
import type { Field, Option } from '../grid'
import { attempt } from '../state'
import Menu from './Menu.vue'

const props = defineProps<{ fields: Field[]; placeholder?: string }>()
const filters = useFilters()
const menu = ref<InstanceType<typeof Menu>>()
const field = ref<Field>()
const options = ref<Option[]>()
const find = ref('')

const active = computed(() => props.fields.filter((f) => filters.all(f.id).length))
const found = computed(() => options.value?.filter((o) => (o.title ?? o.value).toLowerCase().includes(find.value.toLowerCase())))

function summary(f: Field) {
  const values = filters.all(f.id)
  if (!f.options) return f.unit === '$' ? `$${values[0]}` : `${values[0]} ${f.unit ?? ''}`
  return values.length > 2 ? `${values.length} selected` : values.map(label).join(' or ')
}

async function pick(f: Field) {
  field.value = f
  find.value = ''
  options.value = undefined
  menu.value?.open()
  nextTick(() => document.querySelector<HTMLInputElement>('.filter-find')?.focus())
  if (f.options) await attempt(async () => (options.value = await f.options!()))
}
function toggle(value: string) {
  const now = filters.all(field.value!.id)
  filters.set({ [field.value!.id]: now.includes(value) ? now.filter((v) => v !== value) : [...now, value] })
}

let typing = 0
function search(text: string) {
  clearTimeout(typing)
  typing = window.setTimeout(() => filters.set({ search: text }), 250)
}
const clear = () => filters.set(Object.fromEntries(['search', ...props.fields.map((f) => f.id)].map((id) => [id, undefined])))
</script>

<template>
  <div class="bar">
    <label class="search">
      <Search :size="15" /><input type="search" :value="filters.one('search')" :placeholder="placeholder ?? 'Search'" aria-label="Search" @input="search(($event.target as HTMLInputElement).value)" />
    </label>
    <Menu v-if="fields.length" ref="menu" @open="field = undefined">
      <template #button><ListFilter :size="15" />Filter</template>
      <template #default="{ close }">
        <template v-if="field">
          <form class="pick" @submit.prevent="close(); field = undefined">
            <div class="head2"><strong>{{ field.title }}</strong><button type="button" class="link" @click="field = undefined">All filters</button></div>
            <template v-if="field.options">
              <input v-model="find" class="filter-find" type="search" :placeholder="`Find ${field.title.toLowerCase()}`" aria-label="Find a value" />
              <p v-if="!found" class="quiet small">Loading…</p>
              <p v-else-if="!found.length" class="quiet small">Nothing found</p>
              <label v-for="o in found?.slice(0, 200)" :key="o.value" class="item">
                <input type="checkbox" :checked="filters.all(field.id).includes(o.value)" @change="toggle(o.value)" />
                <span>{{ o.title ?? label(o.value) }}</span><small v-if="o.count !== undefined">{{ o.count.toLocaleString('en-US') }}</small>
              </label>
            </template>
            <label v-else class="amount"><span v-if="field.unit === '$'">$</span><input class="filter-find" type="number" min="0" step="any" :value="filters.one(field.id)" :aria-label="field.title" @change="filters.set({ [field.id]: ($event.target as HTMLInputElement).value })" /><span v-if="field.unit !== '$'">{{ field.unit }}</span></label>
          </form>
        </template>
        <button v-for="f in field ? [] : fields" :key="f.id" type="button" class="item" @click="pick(f)">
          <span>{{ f.title }}</span><small v-if="filters.all(f.id).length">{{ summary(f) }}</small>
        </button>
      </template>
    </Menu>
    <span v-for="f in active" :key="f.id" class="chip">
      <button type="button" @click="pick(f)">{{ f.title }}: <strong>{{ summary(f) }}</strong></button>
      <button type="button" :aria-label="`Remove the ${f.title} filter`" @click="filters.set({ [f.id]: undefined })"><X :size="13" /></button>
    </span>
    <button v-if="active.length > 1" type="button" class="link" @click="clear">Clear all</button>
  </div>
</template>

<style scoped>
.bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; min-width: 0; }
.search { position: relative; }
.search svg { position: absolute; top: calc(50% - 8px); left: 9px; color: var(--ink-3); pointer-events: none; }
.search input { width: 220px; padding-left: 30px; }
.chip { display: inline-flex; align-items: center; min-height: 32px; border: 1px solid var(--accent-line); border-radius: var(--radius); background: var(--accent-wash); }
.chip button { display: inline-flex; align-items: center; gap: 4px; min-height: 30px; padding: 0 4px 0 10px; border: 0; background: none; cursor: pointer; }
.chip button + button { padding: 0 8px 0 4px; color: var(--ink-2); }
.chip strong { font-weight: 600; max-width: 260px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.pick { display: grid; gap: 2px; width: 280px; max-width: 100%; }
.pick > input { margin: 4px 0; }
.head2 { display: flex; justify-content: space-between; padding: 6px 8px 2px; }
.item span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.item small { margin-left: auto; padding-left: 16px; color: var(--ink-3); font-variant-numeric: tabular-nums; white-space: nowrap; }
.amount { display: flex; align-items: center; gap: 8px; padding: 4px 8px 8px; }
p { padding: 8px; }
@media (max-width: 720px) { .search input { width: 100%; } .search { flex: 1 1 150px; } }
</style>
