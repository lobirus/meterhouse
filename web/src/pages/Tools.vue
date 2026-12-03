<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { api, type Named, type ToolServer } from '../api'
import { lastMonth } from '../filters'
import type { Column } from '../grid'
import { usageColumns } from '../metrics'
import { attempt, is, notify } from '../state'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'
import ProviderTable from '../ui/ProviderTable.vue'
import Setup from '../ui/Setup.vue'

type Row = ToolServer['tools'][number] & { id: string; server: string; usage?: Named }
const rows = ref<Row[]>()
const servers = ref<ToolServer[]>([])
const own = computed(() => servers.value.filter((s) => s.own_account))
const problems = computed(() => servers.value.flatMap((s) => (s.problem && !s.own_account ? [s.problem] : [])))
const open = ref<Row>()
const connecting = ref(false)
const table = ref<{ add: () => void }>()

async function load() {
  const [list, usage] = await Promise.all([api<ToolServer[]>('tools'), api<Named[]>(`usage?by=target&api=tools&${lastMonth()}`)])
  servers.value = list
  rows.value = list.flatMap((s) => s.tools.map((t) => {
    const id = `${s.name}/${t.name}`
    return { ...t, id, server: s.name, usage: usage.find((u) => u.name === id) }
  }))
}

// People come back here from the sign-in page of a server.
const route = useRoute()
const router = useRouter()
const { code, state, iss, error, error_description } = route.query
if (state) {
  router.replace({ query: {} })
  attempt(async () => {
    const { name } = await api<{ name: string }>('tools/sign-in', 'POST', { code: code ?? '', state, iss, error, error_description })
    notify(`Signed in to ${name}`)
  }).finally(() => attempt(load))
} else {
  attempt(load)
}
const signIn = (s: ToolServer) => attempt(async () => {
  location.href = (await api<{ link: string }>(`tools/${s.name}/sign-in`, 'POST')).link
})
const signOut = (s: ToolServer) => attempt(async () => {
  await api(`tools/${s.name}/sign-in`, 'DELETE')
  await load()
})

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
  <section v-if="own.length" class="own">
    <h2>Your accounts</h2>
    <div v-for="s in own" :key="s.name">
      <strong>{{ s.title }}</strong>
      <span v-if="!s.signed_in" class="status">Not signed in</span>
      <span v-else class="status" :class="s.problem ? 'warn' : 'good'">{{ s.problem ?? 'Signed in' }}</span>
      <button v-if="s.signed_in && !s.problem" class="link" @click="signOut(s)">Sign out</button>
      <button v-else class="link" @click="signIn(s)">Sign in</button>
    </div>
  </section>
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
.own { margin: 16px 0; padding: 14px 16px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); }
.own h2 { margin: 0 0 6px; }
.own div { display: grid; grid-template-columns: 220px 1fr auto; align-items: center; gap: 16px; padding: 6px 0; }
.text { white-space: pre-line; }
h3 + * { margin-top: 8px; }
dl { display: grid; grid-template-columns: max-content 1fr; gap: 6px 16px; }
dd { color: var(--ink-2); }
</style>
