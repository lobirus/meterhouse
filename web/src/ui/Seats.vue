<script setup lang="ts">
import { computed, onUnmounted, reactive, ref } from 'vue'
import { api, type Limits, type Subscription } from '../api'
import { attempt } from '../state'
import Copy from './Copy.vue'

/** Subscriptions that people sign in to themselves. With a title, nothing shows when none are turned on. */
const props = defineProps<{ title?: string; secret?: string }>()
const seats = ref<Subscription[]>()
const pending = reactive<Record<string, { link: string; code: string }>>({})
const limits = reactive<Record<string, Limits>>({})
const names: Record<string, string> = { rolling: 'Last 5 hours', weekly: 'This week', monthly: 'This month' }

async function load() {
  const first = !seats.value
  seats.value = await api<Subscription[]>('subscriptions')
  if (first && seats.value.some((s) => s.signed_in)) agent.value = 'other'
  for (const seat of seats.value) {
    if (seat.signed_in || seat.problem) delete pending[seat.name]
    if (seat.signed_in && !(seat.name in limits)) {
      limits[seat.name] = null
      api<Limits>(`subscriptions/${seat.name}/limits`).then((l) => (limits[seat.name] = l), () => {})
    }
  }
}
attempt(load)
// Notices when the sign-in is approved in the other tab.
const timer = setInterval(() => Object.keys(pending).length && load().catch(() => {}), 3000)
onUnmounted(() => clearInterval(timer))

const signIn = (name: string) => attempt(async () => {
  pending[name] = await api(`subscriptions/${name}`, 'POST')
  await load()
})
const signOut = (name: string) => attempt(async () => {
  await api(`subscriptions/${name}`, 'DELETE')
  delete limits[name]
  await load()
})

const key = computed(() => props.secret || 'mh-...')
const claude = computed(() => `export ANTHROPIC_BASE_URL=${location.origin}\nexport ANTHROPIC_CUSTOM_HEADERS="x-meterhouse-key: ${key.value}"`)

// Coding agents that sign in themselves. Their requests go to the provider's own address here.
const agent = ref<'opencode' | 'malac' | 'other'>('opencode')
const address = (seat: Subscription) => `${location.origin}/${seat.name}/v1`
const opencode = (seat: Subscription) =>
  JSON.stringify({ providers: { [seat.name]: { settings: { baseURL: address(seat) }, headers: { 'x-meterhouse-key': key.value } } } }, null, 2)
const malac = (seat: Subscription) =>
  `echo ${key.value} | malac provider add ${seat.name} --api-key-stdin --base-url ${address(seat)} --sign-in ${seat.sign_in_url}\nmalac provider login ${seat.name}`
</script>

<template>
  <h2 v-if="title && seats?.length" class="title">{{ title }}</h2>
  <div v-if="seats?.length" class="seats">
    <section v-for="seat in seats" :key="seat.name" class="panel padded">
      <div class="top">
        <h2>{{ seat.title }}</h2>
        <div v-if="seat.auth === 'sign-in'" class="tabs" aria-label="Coding agent">
          <button type="button" :aria-pressed="agent === 'opencode'" @click="agent = 'opencode'">OpenCode</button>
          <button type="button" :aria-pressed="agent === 'malac'" @click="agent = 'malac'">malac</button>
          <button type="button" :aria-pressed="agent === 'other'" @click="agent = 'other'">Other apps</button>
        </div>
      </div>

      <template v-if="seat.auth === 'claude-login'">
        <p class="quiet">Sign in to Claude Code with your own subscription as usual. Then set these{{ secret ? '' : ', with one of your Meterhouse keys' }}:</p>
        <Copy :text="claude" />
      </template>

      <template v-else-if="agent === 'opencode'">
        <p class="quiet">Run <code>/connect</code> in OpenCode and sign in with your own account. Then add this to <code>~/.config/opencode/opencode.jsonc</code>:</p>
        <Copy :text="opencode(seat)" />
      </template>

      <template v-else-if="agent === 'malac'">
        <p class="quiet">Sign in with your own account in your browser:</p>
        <Copy :text="malac(seat)" />
      </template>

      <template v-else-if="pending[seat.name]">
        <p>Approve code <strong class="mono">{{ pending[seat.name]!.code }}</strong> and pick the team that has your subscription. The page may call Meterhouse an unknown app.</p>
        <div class="actions"><a class="button main" :href="pending[seat.name]!.link" target="_blank" rel="noopener">Open the sign-in page</a></div>
        <p class="quiet">Signed in to that account in another browser or profile? Paste the link there:</p>
        <Copy :text="pending[seat.name]!.link" label="Copy link" />
        <p class="quiet" role="status">Waiting for your approval…</p>
      </template>

      <template v-else-if="seat.signed_in">
        <dl v-if="limits[seat.name]" class="limits">
          <div v-for="(limit, name) in limits[seat.name]!" :key="name">
            <dt>{{ names[name] ?? name }}</dt>
            <dd>{{ limit.percent }}% used</dd>
            <div class="meter"><div :class="{ high: limit.percent >= 90 }" :style="{ width: `${Math.min(limit.percent, 100)}%` }" /></div>
          </div>
        </dl>
        <p class="status good">Signed in</p>
        <p class="quiet">Your Meterhouse keys can use models named <code>{{ seat.name }}/…</code></p>
        <div class="actions"><button class="button" @click="signOut(seat.name)">Sign out</button></div>
      </template>

      <template v-else>
        <p v-if="seat.problem" class="error" role="alert">{{ seat.problem }}</p>
        <p v-else class="quiet">Meterhouse can keep your sign-in for agents that cannot sign in themselves. Only your own keys can use it.</p>
        <div class="actions"><button class="button main" @click="signIn(seat.name)">{{ seat.problem ? 'Try again' : 'Sign in' }}</button></div>
      </template>
    </section>
  </div>
  <div v-else-if="seats && !title" class="panel empty">
    <h2>No subscriptions are turned on</h2>
    <p>An administrator can turn them on under Providers.</p>
  </div>
</template>

<style scoped>
.title { margin: 32px 0 12px; }
.seats { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 380px), 1fr)); align-items: start; gap: 16px; }
section { display: grid; gap: 14px; }
.top { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.limits { display: grid; gap: 12px; }
.limits > div { display: grid; grid-template-columns: 1fr auto; gap: 4px; }
dd { color: var(--ink-2); font-variant-numeric: tabular-nums; }
.meter { grid-column: 1 / -1; height: 8px; border-radius: 4px; background: var(--accent-wash); overflow: hidden; }
.meter div { height: 100%; border-radius: 4px; background: var(--accent); }
.meter .high { background: var(--bad); }
</style>
