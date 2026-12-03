<script setup lang="ts">
import { Plus, X } from '@lucide/vue'
import { ref, watch } from 'vue'

/** A list of names, each with a value. */
const props = defineProps<{ choices?: Record<string, string>; name: string; value: string }>()
const model = defineModel<Record<string, string>>({ required: true })
const rows = ref(Object.entries(model.value))
watch(rows, () => (model.value = Object.fromEntries(rows.value.filter(([name, value]) => name.trim() && value))), { deep: true })
const add = () => rows.value.push(['', Object.keys(props.choices ?? {})[0] ?? ''])
</script>

<template>
  <div class="pairs">
    <div v-for="(row, i) in rows" :key="i">
      <input v-model="row[0]" :aria-label="name" :placeholder="name" />
      <select v-if="choices" v-model="row[1]" :aria-label="value"><option v-for="(title, id) in choices" :key="id" :value="id">{{ title }}</option></select>
      <input v-else v-model="row[1]" :aria-label="value" :placeholder="value" />
      <button type="button" class="icon" aria-label="Remove" @click="rows.splice(i, 1)"><X :size="15" /></button>
    </div>
    <button type="button" class="link" @click="add"><Plus :size="14" /> Add a {{ name.toLowerCase() }}</button>
  </div>
</template>

<style scoped>
.pairs { display: grid; gap: 6px; justify-items: start; }
.pairs > div { display: grid; grid-template-columns: 1fr 1fr auto; gap: 6px; width: 100%; }
.link { display: inline-flex; align-items: center; gap: 4px; }
</style>
