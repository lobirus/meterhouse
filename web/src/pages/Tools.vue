<script setup lang="ts">
import { ref } from 'vue'
import { api, type Named, type ToolServer } from '../api'
import { lastMonth } from '../filters'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, is } from '../state'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'
import ProviderTable from '../ui/ProviderTable.vue'
import Setup from '../ui/Setup.vue'

type Row = ToolServer['tools'][number] & { id: string; server: string; usage?: Named }
const rows = ref<Row[]>()
const problems = ref<string[]>([])
const open = ref<Row>()
const connecting = ref(false)
const table = ref<{ add: () => void }>()

async function load() {
  const [servers, usage] = await Promise.all([api<ToolServer[]>('tools'), api<Named[]>(`usage?by=target&api=tools&${lastMonth()}`)])
  problems.value = servers.flatMap((s) => (s.problem ? [s.problem] : []))
  rows.value = servers.flatMap((s) => s.tools.map((t) => {
    const id = `${s.name}/${t.name}`
    return { ...t, id, server: s.name, usage: usage.find((u) => u.name === id) }
  }))
}
attempt(load)

const columns: Column<Row>[] = [
  { id: 'name', title: 'Tool', value: (t) => t.name, width: 220 },
  { id: 'server', title: 'Server', value: (t) => t.server, width: 120, filter: true },
  { id: 'description', title: 'What it does', value: (t) => t.description ?? null, width: 330 },
  ...usageColumns<Row>((t) => t.usage, ['requests', 'errors', 'typical'], ' (30d)'),
]
const address = `${location.origin}/mcp`
const bearer = 'Bearer YOUR_KEY'
const json = JSON.stringify({ mcpServers: { meterhouse: { type: 'http', url: address, headers: { Authorization: bearer } } } }, null, 2)
</script>

<template>
  <div class="head">
    <div>
      <h1>Tools</h1>
      <p>Your agents reach the tools of every MCP server at one address, with their Meterhouse key.</p>
    </div>
    <div class="actions">
      <button class="button" @click="connecting = true">Connect an agent</button>
      <button v-if="is('admin')" class="button main" @click="table?.add()">Add a server</button>
    </div>
  </div>

  <ProviderTable v-if="is('admin', 'viewer')" ref="table" tools @changed="attempt(load)" />
  <p v-for="p in problems" :key="p" class="status warn problem">{{ p }}</p>
  <h2 v-if="is('admin', 'viewer')">Every tool</h2>
  <Grid name="Tools" :columns="columns" :rows="rows" :id="(t) => t.id" sort="server" opens :current="open?.id" @open="open = open?.id === $event.id ? undefined : $event" @refresh="attempt(load)">
    <template #cell-name="{ row }"><code>{{ row.name }}</code></template>
    <template #empty><h2>No tools</h2><p>No MCP server is connected, or nothing matches these filters.</p></template>
  </Grid>

  <Drawer v-if="open" :title="open.name" @close="open = undefined">
    <div class="form">
      <p class="text">{{ open.description }}</p>
      <div>
        <h3>In rules</h3>
        <p><code>tools/{{ open.id }}</code></p>
      </div>
      <div v-if="Object.keys(open.inputSchema?.properties ?? {}).length">
        <h3>What it needs</h3>
        <dl><template v-for="(field, name) in open.inputSchema!.properties" :key="name"><dt><code>{{ name }}</code></dt><dd>{{ field.description ?? field.type }}</dd></template></dl>
      </div>
      <div class="actions"><RouterLink class="button" :to="{ path: '/requests', query: { api: 'tools', model: open.name } }">Calls</RouterLink></div>
    </div>
  </Drawer>
  <Drawer v-else-if="connecting" title="Connect an agent" @close="connecting = false">
    <div class="form">
      <div><h3>Claude Code</h3><Setup :setup="{ code: `claude mcp add --transport http meterhouse ${address} --header &quot;Authorization: ${bearer}&quot;` }" /></div>
      <div><h3>Cursor and others</h3><Setup :setup="{ file: 'mcp.json', code: json }" /></div>
      <p class="quiet">For the tools of one server only, use {{ address }}/name. At {{ address }}/meterhouse an agent can look up usage and manage Meterhouse, with a key that may do so.</p>
    </div>
  </Drawer>
</template>

<style scoped>
.problem { margin: 12px 0; }
h2 { margin: 24px 0 10px; }
.text { white-space: pre-line; }
h3 + * { margin-top: 8px; }
dl { display: grid; grid-template-columns: max-content 1fr; gap: 6px 16px; }
dd { color: var(--ink-2); }
</style>
