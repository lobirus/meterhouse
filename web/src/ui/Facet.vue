<script setup lang="ts">
import { ChevronRight } from '@lucide/vue'
import { computed, ref, shallowRef, watch } from 'vue'
import { useRoute } from 'vue-router'
import { label, useFilters } from '../filters'
import type { Field, Option } from '../grid'
import { attempt, state } from '../state'

/** One filter in the column beside a list. */
const props = defineProps<{ field: Field }>()
const route = useRoute()
const filters = useFilters()
const chosen = computed(() => filters.all(props.field.id))
const opened = computed(() => (state.preferences.facets ?? ['outcome', 'model', 'user', 'app']).includes(props.field.id))
function toggle() {
  const now = state.preferences.facets ?? ['outcome', 'model', 'user', 'app']
  state.preferences.facets = opened.value ? now.filter((f) => f !== props.field.id) : [...now, props.field.id]
}

const options = shallowRef<Option[]>()
const all = ref(false)
const find = ref('')
const FEW = 6
watch([() => JSON.stringify(route.query), opened], () => {
  if (opened.value && props.field.options) attempt(async () => (options.value = await props.field.options!()))
}, { immediate: true })
/** What is chosen stays in the list, even when the other filters leave none of it. */
const list = computed(() => {
  const gone = chosen.value.filter((v) => !options.value?.some((o) => o.value === v)).map((value): Option => ({ value, count: 0 }))
  return [...gone, ...(options.value ?? [])].filter((o) => (o.title ?? label(o.value)).toLowerCase().includes(find.value.toLowerCase()))
})
const shown = computed(() => list.value.slice(0, all.value ? 200 : FEW))
const pick = (value: string) => filters.set({ [props.field.id]: chosen.value.includes(value) ? chosen.value.filter((v) => v !== value) : [...chosen.value, value] })
</script>

<template>
  <section>
    <button type="button" class="title" :aria-expanded="opened" @click="toggle"><ChevronRight :size="14" />{{ field.title }}<small v-if="chosen.length">{{ field.options ? chosen.length : `${field.unit === '$' ? '$' : ''}${chosen[0]}` }}</small></button>
    <div v-if="opened" class="values">
      <template v-if="field.options">
        <input v-if="all && (options?.length ?? 0) > 12" v-model="find" type="search" :placeholder="`Find ${field.title.toLowerCase()}`" :aria-label="`Find ${field.title.toLowerCase()}`" />
        <label v-for="o in shown" :key="o.value" class="item" :title="o.title ?? label(o.value)">
          <input type="checkbox" :checked="chosen.includes(o.value)" @change="pick(o.value)" /><span>{{ o.title ?? label(o.value) }}</span><small>{{ o.count?.toLocaleString('en-US') }}</small>
        </label>
        <p v-if="options && !list.length" class="faint small">Nothing to choose</p>
        <button v-if="list.length > FEW && !find" type="button" class="link small" @click="all = !all">{{ all ? 'Show fewer' : `Show all ${list.length}` }}</button>
      </template>
      <label v-else class="amount"><span v-if="field.unit === '$'">$</span><input type="number" min="0" step="any" :value="filters.one(field.id)" :aria-label="field.title" @change="filters.set({ [field.id]: ($event.target as HTMLInputElement).value })" /><span v-if="field.unit !== '$'">{{ field.unit }}</span></label>
    </div>
  </section>
</template>

<style scoped>
section { padding: 4px 0; border-top: 1px solid var(--line); }
.title { display: flex; align-items: center; gap: 4px; width: 100%; min-height: 32px; padding: 0 4px 0 0; border: 0; background: none; font-weight: 500; text-align: left; cursor: pointer; }
.title svg { color: var(--ink-3); transition: transform var(--ease); }
.title[aria-expanded='true'] svg { transform: rotate(90deg); }
.title small { margin-left: auto; min-width: 18px; padding: 0 5px; border-radius: var(--radius-s); background: var(--solid); color: var(--on-solid); font-size: 12px; text-align: center; }
.values { padding: 0 0 8px; }
.item { min-height: 28px; padding: 0 4px; }
.item span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.item small { padding-left: 8px; color: var(--ink-2); font-size: 12px; font-variant-numeric: tabular-nums; }
.link { margin: 4px 4px 0 26px; color: var(--ink-2); }
p { padding: 4px 26px; }
.amount { display: flex; align-items: center; gap: 8px; padding: 0 4px; }
.values > input { margin-bottom: 4px; }
@media (max-width: 720px) { .item, .title { min-height: 44px; } }
</style>
