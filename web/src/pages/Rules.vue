<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Find, type Key, type Model, type Named, type Person, type Route, type Rule, type Team, type ToolServer } from '../api'
import { lastMonth } from '../filters'
import { count } from '../format'
import type { Column, Option } from '../grid'
import { attempt, is, notify, state } from '../state'
import Chips from '../ui/Chips.vue'
import Drawer from '../ui/Drawer.vue'
import Grid from '../ui/Grid.vue'

const admin = is('admin')
const edits = is('admin', 'manager')
const rules = ref<Rule[]>()
const openId = ref<number | null>()
const form = ref<Rule>()
/** How many requests each guardrail did something to in the last 30 days. */
const acted = ref(new Map<string, number>())
const people = ref<Option[]>([])
const models = ref<Option[]>([])

const kinds: Record<Rule['kind'], string> = {
  limit: 'Limit', allow: 'Allowed models', block: 'Blocked models', guard: 'Guardrail', cache: 'Repeated answers', keep: 'Kept text',
}
const about: Record<Rule['kind'], string> = {
  limit: 'A budget, or how much people can use at a time.',
  allow: 'Only these models can be used. If several of these rules apply, a model has to be in all of them.',
  block: 'These models cannot be used.',
  guard: 'Looks for personal data, secrets, words or anything your policy forbids.',
  cache: 'Answers the same request from memory, without paying for it again.',
  keep: 'Lets people read the text of their own requests later, and administrators that of everyone. It is encrypted.',
}
const finds: Record<Find, string> = {
  email: 'Email addresses', phone: 'Phone numbers', card: 'Card numbers', iban: 'Bank accounts (IBAN)', ip: 'IP addresses', ssn: 'US social security numbers', secret: 'API keys, tokens and passwords',
}
const eachOf = { together: 'together', team: 'for each team', person: 'for each person', project: 'for each project', key: 'for each key' }

const load = async () => {
  const tags = api<Named[]>(`usage?by=tag&${lastMonth()}`)
  rules.value = await api<Rule[]>('rules')
  acted.value = new Map((await tags).map((t) => [t.name, t.requests]))
}
attempt(load)
if (edits) attempt(async () => {
  const [teams, all, keys, routes, list] = await Promise.all([api<Team[]>('teams'), api<Person[]>('people'), api<Key[]>('keys'), api<Route[]>('routes'), api<Model[]>('models')])
  people.value = [
    ...teams.map((t) => ({ value: `team:${t.name}`, title: `Team ${t.name}` })),
    ...all.map((p) => ({ value: `person:${p.email}`, title: p.email })),
    ...(admin ? [...new Set(keys.map((k) => k.project))].filter(Boolean).map((p) => ({ value: `project:${p}`, title: `Project ${p}` })) : []),
    ...(admin ? keys.filter((k) => !k.revoked_at).map((k) => ({ value: `key:${k.prefix}`, title: `Key ${k.prefix}… (${k.email})` })) : []),
  ]
  models.value = [
    ...routes.map((r) => ({ value: r.name })),
    ...[...new Set(list.map((m) => m.provider))].map((p) => ({ value: `${p}/*`, title: `Everything from ${p}` })),
    ...list.map((m) => ({ value: m.name })),
  ]
  // MCP servers can take a moment to answer.
  const servers = await api<ToolServer[]>('tools')
  models.value.push(...servers.flatMap((s) => [{ value: `tools/${s.name}/*`, title: `Every tool of ${s.title}` }, ...s.tools.map((t) => ({ value: `tools/${s.name}/${t.name}` }))]))
})

const measure = (rule: Rule, n: number) => (rule.measure === 'cost' ? `$${n.toLocaleString('en-US', { maximumFractionDigits: n < 1 ? 4 : 2 })}` : `${count(n)} ${rule.measure === 'tokens' ? 'tokens' : 'requests'}`)
function describe(r: Rule): string {
  if (r.kind === 'limit') {
    const per = r.measure === 'parallel' ? 'at a time' : `per ${r.per}`
    return `${measure(r, r.amount!)} ${per}${r.each === 'together' ? '' : ` ${eachOf[r.each!]}`}${r.then === 'warn' ? ', only notify' : ''}`
  }
  if (r.kind === 'guard') {
    const what = [...r.find!.map((f) => finds[f]), ...(r.words!.length ? [`${r.words!.length} words`] : []), ...(r.policy ? ['a policy'] : []), ...(r.url ? ['a service'] : [])].join(', ')
    return `${{ hide: 'Hide', stop: 'Stop', note: 'Mark' }[r.then as 'hide']}: ${what}`
  }
  if (r.kind === 'cache') return `Repeat answers for ${r.minutes} minutes${r.embed ? ', also to similar questions' : ''}`
  if (r.kind === 'keep') return `Keep text for ${r.days} days`
  return r.models.join(', ')
}
const named = (who: string) => who.replace(/^(team|project|key):/, (_, kind) => `${kind[0].toUpperCase()}${kind.slice(1)} `).replace('person:', '')
/** The highest share of the limit that anyone has used. */
const most = (r: Rule) => (r.kind === 'limit' && r.amount && r.measure !== 'parallel' ? Math.max(0, ...r.used!.map((u) => u.used)) / r.amount : null)

const tag = (r: Rule) => `guardrail:${r.title}`

const columns: Column<Rule>[] = [
  { id: 'title', title: 'Rule', value: (r) => r.title || kinds[r.kind], width: 170 },
  { id: 'kind', title: 'Kind', value: (r) => kinds[r.kind], width: 135, filter: true },
  { id: 'what', title: 'What', value: describe, width: 270 },
  { id: 'who', title: 'Applies to', value: (r) => r.who.map(named).join(', ') || 'Everyone', width: 130 },
  { id: 'models', title: 'Models', value: (r) => r.models.join(', ') || 'All', width: 115 },
  { id: 'used', title: 'Used', type: 'percent', value: most, width: 125 },
  { id: 'status', title: 'Status', value: (r) => (r.enabled ? 'On' : 'Off'), width: 85, filter: true },
  { id: 'source', title: 'Set in', value: (r) => (r.id === null ? 'meterhouse.toml' : 'Console'), width: 130, hidden: true },
]

const empty = (): Rule => ({
  id: null, title: '', enabled: true, who: is('manager') ? [`team:${state.me!.team}`] : [], models: [], kind: 'limit',
  measure: 'cost', amount: 100, per: 'month', each: 'together', then: 'stop',
  find: [], words: [], policy: '', judge: '', url: '', answers: false, minutes: 60, embed: '', similar: 0.95, days: 30,
})
function edit(rule?: Rule) {
  if (rule?.id === null && !rule.used) return notify('This rule is set in meterhouse.toml. Change it there')
  form.value = { ...empty(), ...(rule && JSON.parse(JSON.stringify(rule))) }
  openId.value = rule?.id
}
function choose(kind: Rule['kind']) {
  form.value!.kind = kind
  form.value!.then = kind === 'guard' ? 'hide' : 'stop'
}
const key = (r: Rule) => r.id ?? `${r.title} ${describe(r)} ${r.who}`
const fixed = computed(() => !edits || (!!form.value?.used && (form.value.id === null || (!admin && !form.value.by_manager))))

const fieldsOf: Record<Rule['kind'], (keyof Rule)[]> = {
  limit: ['measure', 'amount', 'per', 'each', 'then'], allow: [], block: [], cache: ['minutes', 'each', 'embed', 'similar'], keep: ['days'],
  guard: ['find', 'words', 'policy', 'judge', 'url', 'then', 'answers'],
}
const save = () => attempt(async () => {
  const f = form.value!
  const body = Object.fromEntries((['title', 'enabled', 'who', 'models', 'kind', ...fieldsOf[f.kind]] as (keyof Rule)[]).map((name) => [name, f[name]]))
  await api(f.id === null ? 'rules' : `rules/${f.id}`, f.id === null ? 'POST' : 'PUT', body)
  form.value = undefined
  await load()
})
const remove = () => attempt(async () => {
  await api(`rules/${form.value!.id}`, 'DELETE')
  form.value = undefined
  await load()
})
</script>

<template>
  <div class="head">
    <div>
      <h1>Rules</h1>
      <p>{{ edits ? 'Budgets, limits, allowed models, guardrails and what to keep.' : 'What applies to you.' }}</p>
    </div>
    <button v-if="edits" class="button main" @click="edit()">Add a rule</button>
  </div>

  <Grid name="Rules" :columns="columns" :rows="rules" :id="key" sort="title" opens :current="form?.used ? key(form) : undefined" @open="form?.used && key(form) === key($event) ? (form = undefined) : edit($event)" @refresh="attempt(load)">
    <template #cell-status="{ row }"><span class="status" :class="row.enabled ? 'good' : ''">{{ row.enabled ? 'On' : 'Off' }}</span></template>
    <template #cell-used="{ row }">
      <span v-if="most(row) !== null" class="used"><span class="meter"><i :class="most(row)! >= 1 ? 'bad' : most(row)! >= 0.8 ? 'warn' : ''" :style="{ width: `${Math.min(most(row)!, 1) * 100}%` }" /></span>{{ Math.round(most(row)! * 100) }}%</span>
      <RouterLink v-else-if="row.kind === 'guard' && acted.get(tag(row))" :to="{ path: '/requests', query: { tag: tag(row) } }" title="Requests it did something to in the last 30 days" @click.stop>{{ count(acted.get(tag(row))!) }} times</RouterLink>
      <template v-else>–</template>
    </template>
    <template #empty><h2>No rules</h2><p>{{ edits ? 'Everyone can use every model, without a limit.' : 'You can use every model, without a limit.' }}</p></template>
  </Grid>

  <Drawer v-if="form" :title="form.title || (form.used ? describe(form) : 'Add a rule')" @close="form = undefined">
    <form class="form" @submit.prevent="save">
      <p v-if="form.used && form.id === null" class="quiet">This rule is set in <code>meterhouse.toml</code>.</p>
      <p v-else-if="edits && fixed" class="quiet">An administrator made this rule.</p>
      <fieldset class="form" :disabled="fixed">
        <label class="field"><span>Kind</span>
          <select :value="form.kind" @change="choose(($event.target as HTMLSelectElement).value as Rule['kind'])">
            <template v-for="(title, kind) in kinds" :key="kind"><option v-if="admin || fixed || ['limit', 'allow', 'block'].includes(kind)" :value="kind">{{ title }}</option></template>
          </select>
          <small>{{ about[form.kind] }}</small>
        </label>

        <template v-if="form.kind === 'limit'">
          <div class="field">
            <span>At most</span>
            <div class="row">
              <input v-model.number="form.amount" type="number" min="0" step="any" required aria-label="Amount" />
              <select v-model="form.measure" aria-label="Measure"><option value="cost">dollars</option><option value="tokens">tokens</option><option value="requests">requests</option><option value="parallel">requests at a time</option></select>
              <select v-if="form.measure !== 'parallel'" v-model="form.per" aria-label="Period"><option v-for="p in ['minute', 'hour', 'day', 'week', 'month']" :key="p" :value="p">per {{ p }}</option></select>
            </div>
            <small v-if="form.measure === 'cost'">Subscriptions do not count, because they cost nothing extra.</small>
          </div>
          <label class="field"><span>Counted</span><select v-model="form.each"><option v-for="(title, each) in eachOf" :key="each" :value="each">{{ title }}</option></select></label>
          <label class="field"><span>Once it is reached</span><select v-model="form.then"><option value="stop">Stop requests</option><option value="warn">Only notify</option></select>
            <small>A model name with several models moves on to the next one that still has room.</small>
          </label>
        </template>

        <template v-if="form.kind === 'guard'">
          <fieldset class="checks"><legend>Look for</legend>
            <label v-for="(title, id) in finds" :key="id"><input v-model="form.find" type="checkbox" :value="id" /> {{ title }}</label>
          </fieldset>
          <div class="field"><span>Words</span><Chips v-model="form.words!" :options="[]" free label="Words" placeholder="Project X" /><small>Or a regular expression between slashes, such as <code>/acct-\d+/</code></small></div>
          <label class="field"><span>Policy</span><textarea v-model="form.policy" rows="3" placeholder="No legal or medical advice" /><small>In your own words. A model decides whether a request breaks it.</small></label>
          <label v-if="form.policy" class="field"><span>Model that decides</span><input v-model="form.judge" list="judges" required /><datalist id="judges"><option v-for="m in models" :key="m.value">{{ m.value }}</option></datalist><small>Pick a fast one, because every request waits for it.</small></label>
          <label class="field"><span>Your own service</span><input v-model="form.url" type="url" placeholder="https://checks.example.com" /><small>Receives <code>{"text": "…"}</code> and answers <code>{"allow": true}</code></small></label>
          <label class="field"><span>If something is found</span><select v-model="form.then"><option value="hide">Hide it from the provider</option><option value="stop">Stop the request</option><option value="note">Only mark the request</option></select>
            <small v-if="form.then === 'hide'">People still see the real values in the answer.</small>
            <small v-if="form.then === 'note'">Find these requests by their tag, such as <code>found:email</code></small>
          </label>
          <label><input v-model="form.answers" type="checkbox" /> Check answers too. They then arrive in one piece.</label>
        </template>

        <label v-if="form.kind === 'cache'" class="field"><span>Remember for (minutes)</span><input v-model.number="form.minutes" type="number" min="1" required /></label>
        <label v-if="form.kind === 'cache'" class="field"><span>Shared</span><select v-model="form.each"><option value="together">by everyone</option><option v-for="e in (['team', 'person', 'project', 'key'] as const)" :key="e" :value="e">only within the same {{ e }}</option></select></label>
        <label v-if="form.kind === 'cache'" class="field"><span>Embedding model</span><input v-model="form.embed" list="embeds" placeholder="Optional" /><datalist id="embeds"><option v-for="m in models.filter((m) => m.value.includes('embed'))" :key="m.value">{{ m.value }}</option></datalist><small>With one, questions that mean the same get the same answer too.</small></label>
        <label v-if="form.kind === 'cache' && form.embed" class="field"><span>How alike they have to be</span><input v-model.number="form.similar" type="number" min="0.5" max="1" step="0.01" required /><small>1 is the same. Below 0.9, answers may not fit.</small></label>
        <label v-if="form.kind === 'keep'" class="field"><span>Keep for (days)</span><input v-model.number="form.days" type="number" min="1" required /></label>

        <div class="field"><span>Applies to</span><Chips v-model="form.who" :options="people" label="Applies to" placeholder="Everyone" /></div>
        <div class="field"><span>Models and tools</span><Chips v-model="form.models" :options="models" free label="Models" :placeholder="['allow', 'block'].includes(form.kind) ? 'openai/*' : 'All models'" /></div>
        <label class="field"><span>Name</span><input v-model="form.title" placeholder="Optional" /></label>
        <label><input v-model="form.enabled" type="checkbox" /> On</label>
      </fieldset>
      <div v-if="!fixed" class="actions end">
        <button v-if="form.id !== null" type="button" class="button danger" @click="remove">Remove</button>
        <button class="button main">Save</button>
      </div>
    </form>
    <section v-if="form.used?.length && form.measure !== 'parallel'">
      <h3>Used this {{ form.per }}</h3>
      <dl><template v-for="u in form.used" :key="u.name"><dt>{{ u.name || 'Together' }}</dt><dd :class="{ bad: u.used >= form.amount! }">{{ measure(form, u.used) }}</dd></template></dl>
    </section>
  </Drawer>
</template>

<style scoped>
fieldset { min-width: 0; margin: 0; padding: 0; border: 0; }
.row { display: flex; gap: 8px; }
.checks { display: grid; gap: 6px; }
legend { margin-bottom: 6px; padding: 0; font-weight: 500; }
.used { display: flex; align-items: center; justify-content: flex-end; gap: 8px; }
.meter { width: 81px; }
section { margin-top: 18px; padding-top: 14px; border-top: 1px solid var(--line); }
dl { display: grid; grid-template-columns: 1fr auto; gap: 6px 16px; margin-top: 8px; }
dd { font-variant-numeric: tabular-nums; }
dd.bad { color: var(--bad); }
</style>
