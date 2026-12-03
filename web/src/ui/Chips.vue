<script setup lang="ts">
import { X } from '@lucide/vue'
import { computed, ref } from 'vue'
import type { Option } from '../grid'

/** Several values, picked from a list or typed. */
const props = defineProps<{ options: Option[]; placeholder?: string; label: string; free?: boolean }>()
const values = defineModel<string[]>({ required: true })
const text = ref('')
const open = ref(false)
const at = ref(0)

const title = (value: string) => props.options.find((o) => o.value === value)?.title ?? value
const found = computed(() => {
  const search = text.value.trim().toLowerCase()
  const left = props.options.filter((o) => !values.value.includes(o.value) && (o.title ?? o.value).toLowerCase().includes(search))
  const own = props.free && search && !props.options.some((o) => o.value === text.value.trim()) ? [{ value: text.value.trim() }] : []
  return [...left.slice(0, 50), ...own] as Option[]
})
function add(option?: Option) {
  if (option) values.value = [...values.value, option.value]
  text.value = ''
  at.value = 0
}
function key(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') at.value = Math.min(at.value + 1, found.value.length - 1)
  else if (e.key === 'ArrowUp') at.value = Math.max(at.value - 1, 0)
  else if (e.key === 'Enter' && (text.value || open.value)) add(found.value[at.value])
  else if (e.key === 'Escape' && open.value) open.value = false
  else if (e.key === 'Backspace' && !text.value) values.value = values.value.slice(0, -1)
  else return void (open.value = true)
  e.preventDefault()
}
</script>

<template>
  <div class="chips">
    <span v-for="v in values" :key="v" class="chip">{{ title(v) }}<button type="button" :aria-label="`Remove ${title(v)}`" @click="values = values.filter((x) => x !== v)"><X :size="12" /></button></span>
    <input
      v-model="text" :aria-label="label" :placeholder="values.length ? '' : placeholder" role="combobox" :aria-expanded="open" autocomplete="off"
      @focus="open = true" @click="open = true" @blur="open = false" @input="at = 0" @keydown="key"
    />
    <ul v-if="open && found.length" role="listbox">
      <li v-for="(o, i) in found" :key="o.value" role="option" :aria-selected="i === at" @pointerdown.prevent="add(o)">{{ o.title ?? o.value }}</li>
    </ul>
  </div>
</template>

<style scoped>
.chips { position: relative; display: flex; flex-wrap: wrap; gap: 4px; padding: 3px; border: 1px solid var(--line-2); border-radius: var(--radius); background: var(--surface); }
.chips:focus-within { outline: 2px solid var(--accent); outline-offset: 1px; }
.chip { display: inline-flex; align-items: center; gap: 4px; max-width: 100%; padding: 1px 4px 1px 8px; border-radius: var(--radius); background: var(--accent-wash); overflow-wrap: anywhere; }
.chip button { display: grid; padding: 3px; border: 0; background: none; color: var(--ink-3); cursor: pointer; }
fieldset:disabled .chip button { display: none; }
input:not([type='checkbox']) { flex: 1; width: 60px; min-width: 60px; min-height: 24px; padding: 0 6px; border: 0; outline: none; }
ul { position: absolute; z-index: 5; inset: calc(100% + 4px) 0 auto; max-height: 240px; padding: 4px; overflow-y: auto; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); box-shadow: var(--shadow); }
li { padding: 5px 8px; border-radius: var(--radius); cursor: pointer; overflow-wrap: anywhere; }
li:hover, li[aria-selected='true'] { background: var(--hover); }
</style>
