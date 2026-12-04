<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { api, type AuditEntry } from '../api'
import { useReport } from '../filters'
import type { Column } from '../grid'
import { attempt } from '../state'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'
import Period from '../ui/Period.vue'

const { period } = useReport()
const entries = ref<AuditEntry[]>()
const open = ref<AuditEntry>()
const load = async () => {
  const range = period.value
  entries.value = await api(`audit?from=${range.from.toISOString()}${range.open ? '' : `&to=${range.to.toISOString()}`}`)
}
watch(period, () => attempt(load), { immediate: true })

const actions: Record<string, string> = {
  'POST login': 'Signed in', 'POST accept': 'Chose a password', 'PUT password': 'Changed their password', 'GET sso': 'Signed in',
  'POST keys': 'Created a key', 'DELETE keys/{prefix}': 'Revoked a key', 'PUT keys/{prefix}': 'Changed a key',
  'POST people': 'Added a person', 'PUT people/{id}': 'Changed a person', 'POST people/{id}/link': 'Made a joining link',
  'POST teams': 'Added a team', 'PUT teams/{id}': 'Renamed a team', 'DELETE teams/{id}': 'Removed a team',
  'POST rules': 'Added a rule', 'PUT rules/{id}': 'Changed a rule', 'DELETE rules/{id}': 'Removed a rule',
  'PUT providers/{name}': 'Changed a provider', 'DELETE providers/{name}': 'Removed a provider', 'PUT routes/{name}': 'Changed a model name',
  'POST subscriptions/{name}': 'Started a provider sign-in', 'DELETE subscriptions/{name}': 'Ended a provider sign-in',
  'PUT prompts/{name}': 'Changed a prompt', 'DELETE prompts/{name}': 'Removed a prompt',
  'PUT settings/{name}': 'Changed settings', 'POST settings/{name}/test': 'Tested settings',
  'POST scim/v2/Users': 'Added a person', 'PUT scim/v2/Users/{id}': 'Changed a person', 'PATCH scim/v2/Users/{id}': 'Changed a person', 'DELETE scim/v2/Users/{id}': 'Disabled a person',
  'POST forgot': 'Asked for a new password',
  'POST tools/{name}/sign-in': 'Started signing in to a server', 'POST tools/sign-in': 'Signed in to a server', 'DELETE tools/{name}/sign-in': 'Signed out of a server',
}
const action = (e: AuditEntry) => {
  if (e.details.worked === false) return 'Failed to sign in'
  return actions[e.action] ?? e.action
}
/** The last part of the address says what was changed. */
const target = (e: AuditEntry) => decodeURIComponent(e.target.split('/')[1] ?? '') || String(e.details.email || e.details.name || e.details.title || e.details.kind || '')

const columns: Column<AuditEntry>[] = [
  { id: 'at', title: 'Time', type: 'date', value: (e) => e.at, width: 135 },
  { id: 'who', title: 'Who', value: (e) => e.who, width: 220, filter: true },
  { id: 'action', title: 'What they did', value: action, width: 220, filter: true },
  { id: 'target', title: 'To', value: target, width: 220 },
  { id: 'address', title: 'From', value: (e) => e.address, width: 140 },
  { id: 'details', title: 'Details', value: (e) => JSON.stringify(e.details), width: 300, hidden: true },
]
const details = computed(() => Object.entries(open.value?.details ?? {}))
</script>

<template>
  <div class="head"><h1>Audit log</h1><Period /></div>
  <Grid name="Audit log" :columns="columns" :rows="entries" :id="(e) => e.id" sort="-at" opens :current="open?.id" @open="open = open?.id === $event.id ? undefined : $event" @refresh="attempt(load)">
    <template #empty><h2>Nothing happened</h2><p>Changes and sign-ins show up here.</p></template>
  </Grid>
  <Drawer v-if="open" :title="action(open)" @close="open = undefined">
    <dl>
      <dt>Who</dt><dd>{{ open.who }}</dd>
      <template v-if="open.address"><dt>From</dt><dd>{{ open.address }}</dd></template>
      <template v-if="target(open)"><dt>To</dt><dd>{{ target(open) }}</dd></template>
      <template v-for="[name, value] in details" :key="name"><dt>{{ name }}</dt><dd><code>{{ typeof value === 'string' ? value : JSON.stringify(value) }}</code></dd></template>
    </dl>
  </Drawer>
</template>

<style scoped>
dl { display: grid; grid-template-columns: 120px 1fr; gap: 6px 16px; }
dt { color: var(--ink-2); }
dd { overflow-wrap: anywhere; }
</style>
