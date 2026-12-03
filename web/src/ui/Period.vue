<script setup lang="ts">
import { CalendarDays, Check } from '@lucide/vue'
import { ref } from 'vue'
import { isoDay, PERIODS, useReport } from '../filters'
import Menu from './Menu.vue'

const { filters, period } = useReport()
const custom = ref({ from: '', to: '' })
const opened = () => (custom.value = { from: isoDay(period.value.from), to: isoDay(period.value.to) })
const chosen = (id: string) => !filters.one('from') && (filters.one('period') || '30d') === id
</script>

<template>
  <Menu right @open="opened">
    <template #button><CalendarDays :size="15" />{{ period.title }}</template>
    <template #default="{ close }">
      <button v-for="(title, id) in PERIODS" :key="id" type="button" class="item" :aria-pressed="chosen(id)" @click="filters.set({ period: id === '30d' ? undefined : id, from: undefined, to: undefined }); close()">
        <span>{{ title }}</span><Check v-if="chosen(id)" :size="15" class="mark" />
      </button>
      <form class="custom" @submit.prevent="filters.set({ ...custom, period: undefined }); close()">
        <label class="field"><span>From</span><input v-model="custom.from" type="date" :max="custom.to" required /></label>
        <label class="field"><span>To</span><input v-model="custom.to" type="date" :min="custom.from" :max="isoDay(new Date())" required /></label>
        <button class="button main">Show these days</button>
      </form>
    </template>
  </Menu>
</template>

<style scoped>
.mark { margin-left: auto; color: var(--accent); }
.custom { display: grid; gap: 8px; margin-top: 6px; padding: 10px 8px 6px; border-top: 1px solid var(--line); }
</style>
