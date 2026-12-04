<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { api } from '../api'
import { label } from '../filters'
import { attempt, notify } from '../state'
import Chips from '../ui/Chips.vue'
import Copy from '../ui/Copy.vue'
import Pairs from '../ui/Pairs.vue'

type Value = string | number | boolean | string[] | Record<string, string>
interface Field {
  id: string; title: string; help?: string; placeholder?: string
  /** Plain text if nothing is said. */
  type?: 'secret' | 'number' | 'list' | 'check' | 'select' | 'lines' | 'pairs'
  choices?: Record<string, string>; start?: Value
}
interface Section { id: string; title: string; about: string; test?: string; fields: Field[] }

const zones = Intl.supportedValuesOf('timeZone')
const sections: Section[] = [
  {
    id: 'general', title: 'General', about: 'Where people find Meterhouse, and how long it remembers.', fields: [
      { id: 'public_url', title: 'Address', placeholder: 'https://ai.example.com', help: 'Links in emails and setup instructions use it.' },
      { id: 'time_zone', title: 'Time zone', type: 'select', choices: Object.fromEntries(['', 'UTC', ...zones].map((z) => [z, z || 'UTC (default)'])), help: 'Days, weeks and months of budgets and reports start here.' },
      { id: 'keep_days', title: 'Delete requests and the audit log after (days)', type: 'number', start: 0, help: '0 keeps them for good. Usage and cost of deleted requests disappear too.' },
      { id: 'check_updates', title: 'Say when there is a new version', type: 'check', start: true, help: 'Asks GitHub once a day.' },
    ],
  },
  {
    id: 'email', title: 'Email', about: 'For invitations, new passwords, alerts and reports. Use your mail server or Postmark.', test: 'Send me a test', fields: [
      { id: 'from', title: 'From address', placeholder: 'ai@example.com' },
      { id: 'from_name', title: 'From name', placeholder: 'Meterhouse' },
      { id: 'smtp', title: 'Mail server (SMTP)', placeholder: 'smtp.example.com:587' },
      { id: 'user', title: 'User name' },
      { id: 'password', title: 'Password', type: 'secret' },
      { id: 'postmark', title: 'Postmark server token', type: 'secret', help: 'Instead of a mail server.' },
    ],
  },
  {
    id: 'sso', title: 'Single sign-on', about: 'People sign in with their company account. Works with Microsoft Entra, Google, Okta, Keycloak and anything else that speaks OpenID Connect. To also add and disable people automatically, point its provisioning (SCIM) at ' + location.origin + '/api/scim/v2, with a key of an administrator that can manage Meterhouse.', test: 'Check the address', fields: [
      { id: 'issuer', title: 'Issuer address', placeholder: 'https://login.microsoftonline.com/your-tenant-id/v2.0' },
      { id: 'client_id', title: 'Client ID' },
      { id: 'client_secret', title: 'Client secret', type: 'secret' },
      { id: 'title', title: 'Name on the button', placeholder: 'your company account' },
      { id: 'domains', title: 'Who can join on their own', type: 'list', placeholder: 'example.com', help: 'Email domains. Everyone else has to be added first.' },
      { id: 'groups_claim', title: 'Where groups are listed', placeholder: 'groups' },
      { id: 'roles', title: 'Roles by group', type: 'pairs', choices: { admin: label('admin'), viewer: label('viewer'), manager: label('manager'), user: label('user') }, help: 'Set at every sign-in. People in none of these groups become users.' },
      { id: 'teams', title: 'Teams by group', type: 'pairs' },
      { id: 'only', title: 'Turn off passwords', type: 'check', help: 'To undo this without signing in: meterhouse settings set sso only=false' },
    ],
  },
  {
    id: 'alerts', title: 'Alerts', about: 'Who hears about budgets and problems.', test: 'Send a test', fields: [
      { id: 'to', title: 'Send to', type: 'list', placeholder: 'ops@example.com', help: 'Email addresses, or webhooks of Slack, Microsoft Teams, Discord and others.' },
      { id: 'limits', title: 'Budgets at 80% and 100%', type: 'check', start: true, help: 'Limits per day, week or month.' },
      { id: 'people', title: 'Also tell people about their own budget, and managers about that of their team', type: 'check', start: true },
      { id: 'failures', title: 'Models that keep failing', type: 'check', start: true },
      { id: 'report', title: 'Usage report', type: 'select', choices: { '': 'None', week: 'Every week', month: 'Every month' } },
    ],
  },
  {
    id: 'export', title: 'Monitoring', about: 'Sends a trace of every request to Datadog, Grafana, Elastic, Splunk, Honeycomb, Langfuse or anything else that reads OpenTelemetry. It has names, tokens, cost and times, and never the text. Prometheus finds its metrics at /metrics.', test: 'Try it', fields: [
      { id: 'otlp', title: 'OpenTelemetry address', placeholder: 'https://otel.example.com:4318' },
      { id: 'headers', title: 'Headers', type: 'lines', placeholder: 'Authorization: Bearer …', help: 'One per line.' },
      { id: 'people', title: 'Include email addresses of people', type: 'check' },
    ],
  },
  {
    id: 'archive', title: 'Archive', about: 'Saves a list of all requests to your own storage every hour, for data warehouses and for later. Works with Amazon S3, Cloudflare R2, Google Cloud Storage, MinIO and anything else that speaks S3. It starts with the last 7 days, and never has the text of requests.', test: 'Try it', fields: [
      { id: 'url', title: 'Address with the bucket', placeholder: 'https://s3.eu-central-1.amazonaws.com/your-bucket' },
      { id: 'region', title: 'Region', placeholder: 'us-east-1' },
      { id: 'access_key', title: 'Access key ID' },
      { id: 'secret_key', title: 'Secret access key', type: 'secret' },
    ],
  },
]

const route = useRoute()
const section = computed(() => sections.find((s) => s.id === route.query.section) ?? sections[0]!)
const all = ref<{ set: Record<string, Record<string, Value>>; fixed: Record<string, Record<string, Value>>; public_url: string }>()
const form = ref<Record<string, Value>>({})
const busy = ref(false)

function fill() {
  const empty = (f: Field): Value => f.start ?? ({ list: [], pairs: {}, check: false, number: 0 } as Record<string, Value>)[f.type ?? ''] ?? ''
  form.value = Object.fromEntries(section.value.fields.map((f) => [f.id, all.value?.set[section.value.id]?.[f.id] ?? empty(f)]))
}
const load = async () => {
  all.value = await api('settings')
  fill()
}
attempt(load)
watch(section, fill)

const fixed = (f: Field) => f.id in (all.value?.fixed[section.value.id] ?? {})
const save = () => attempt(async () => {
  const open = section.value.fields.filter((f) => !fixed(f))
  await api(`settings/${section.value.id}`, 'PUT', Object.fromEntries(open.map((f) => [f.id, form.value[f.id]])))
  await load()
  notify('Saved')
})
const test = async () => {
  busy.value = true
  if (await save()) await attempt(async () => {
    await api(`settings/${section.value.id}/test`, 'POST')
    notify({ sso: 'The sign-in service answers. Try it in a private window', export: 'It works', archive: 'It works' }[section.value.id] ?? 'Sent')
  })
  busy.value = false
}
</script>

<template>
  <div class="head"><h1>Settings</h1></div>
  <div class="split">
    <nav aria-label="Settings">
      <RouterLink v-for="s in sections" :key="s.id" :to="{ query: { section: s.id } }" replace :aria-current="s === section ? 'page' : undefined">{{ s.title }}</RouterLink>
    </nav>
    <form v-if="all" :key="section.id" class="card form" @submit.prevent="save">
      <div><h2>{{ section.title }}</h2><p class="quiet">{{ section.about }}</p></div>
      <div v-if="section.id === 'sso'" class="field"><span>Redirect address for your sign-in service</span><Copy :text="`${all.public_url}/api/sso/callback`" /></div>
      <template v-for="f in section.fields" :key="f.id">
        <label v-if="f.type === 'check'" class="check">
          <input v-model="form[f.id]" type="checkbox" :disabled="fixed(f)" /><span>{{ f.title }}<small v-if="f.help">{{ f.help }}</small></span>
        </label>
        <component :is="['list', 'pairs'].includes(f.type ?? '') ? 'div' : 'label'" v-else class="field">
          <span>{{ f.title }}</span>
          <Chips v-if="f.type === 'list'" v-model="form[f.id] as string[]" :options="[]" free :label="f.title" :placeholder="f.placeholder" />
          <Pairs v-else-if="f.type === 'pairs'" v-model="form[f.id] as Record<string, string>" :choices="f.choices" name="Group" :value="f.id === 'roles' ? 'Role' : 'Team'" />
          <select v-else-if="f.type === 'select'" v-model="form[f.id]" :disabled="fixed(f)"><option v-for="(title, id) in f.choices" :key="id" :value="id">{{ title }}</option></select>
          <textarea v-else-if="f.type === 'lines'" v-model="form[f.id] as string" rows="3" :placeholder="f.placeholder" :disabled="fixed(f)" />
          <input v-else-if="f.type === 'number'" v-model.number="form[f.id]" type="number" min="0" :disabled="fixed(f)" />
          <input v-else v-model="form[f.id]" :type="f.type === 'secret' ? 'password' : 'text'" autocomplete="off" :placeholder="f.placeholder" :disabled="fixed(f)" />
          <small v-if="fixed(f)">Set in <code>meterhouse.toml</code> or the environment.</small>
          <small v-else-if="f.help">{{ f.help }}</small>
        </component>
      </template>
      <div class="actions end">
        <button v-if="section.test" type="button" class="button" :disabled="busy" @click="test">{{ section.test }}</button>
        <button class="button main" :disabled="busy">Save</button>
      </div>
    </form>
  </div>
</template>

<style scoped>
.split { display: grid; grid-template-columns: 180px minmax(0, 620px); gap: 20px; align-items: start; }
nav { display: grid; gap: 2px; }
nav a { padding: 6px 10px; border-radius: var(--radius); color: var(--ink-2); font-weight: 500; text-decoration: none; }
nav a:hover { background: var(--fill); color: var(--ink); }
nav a[aria-current] { background: var(--fill-2); color: var(--ink); }
.card { padding: 24px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); }
@media (max-width: 760px) {
  .split { grid-template-columns: minmax(0, 1fr); }
  nav { display: flex; flex-wrap: wrap; }
}
</style>
