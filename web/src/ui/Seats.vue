<script setup lang="ts">
import { computed, onUnmounted, reactive, ref } from 'vue'
import { agents } from '../agents'
import { api, type Limits, type Model, type Subscription } from '../api'
import { attempt } from '../state'
import Copy from './Copy.vue'
import Setup from './Setup.vue'

/** Subscriptions that people sign in to themselves. With a title, nothing shows when none are turned on. */
const props = defineProps<{ title?: string; secret?: string }>()
const seats = ref<Subscription[]>()
const pending = reactive<Record<string, { link: string; code: string }>>({})
const limits = reactive<Record<string, Limits>>({})
const names: Record<string, string> = { rolling: 'Last 5 hours', weekly: 'This week', monthly: 'This month' }

async function load() {
  seats.value = await api<Subscription[]>('subscriptions')
  if (!models.value.length && seats.value.some((s) => s.signed_in)) models.value = (await api<Model[]>('models')).map((m) => m.name)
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

const usable = agents.filter((a) => !a.noSeats)
const agent = ref(usable.find((a) => a.id === 'opencode')!)
const models = ref<string[]>([])
const of = (seat: Subscription) => models.value.filter((m) => m.startsWith(`${seat.name}/`))
const model = ref('')
const setup = (seat: Subscription) => {
  const to = { url: location.origin, key: key.value, model: model.value || of(seat)[0] || `${seat.name}/model`, name: seat.name, signIn: seat.sign_in_url }
  return (agent.value.seat ?? agent.value.setup)(to)
}
</script>

<template>
  <h2 v-if="title && seats?.length" class="title">{{ title }}</h2>
  <div v-if="seats?.length" class="seats">
    <section v-for="seat in seats" :key="seat.name" class="panel padded">
      <div class="top">
        <h2>{{ seat.title }}</h2>
        <select v-if="seat.auth === 'sign-in'" v-model="agent" aria-label="Coding agent"><option v-for="a in usable" :key="a.id" :value="a">{{ a.title }}</option></select>
      </div>

      <template v-if="seat.auth === 'claude-login'">
        <p class="quiet">Sign in to Claude Code with your own subscription as usual. Then set these{{ secret ? '' : ', with one of your Meterhouse keys' }}:</p>
        <Copy :text="claude" />
      </template>

      <template v-else-if="agent.signsIn">
        <p>{{ agent.signsIn }}</p>
        <Setup :setup="setup(seat)" />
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
        <label v-if="!agent.seat" class="field"><span>Model</span><select v-model="model"><option v-if="!of(seat).includes(model)" value="">{{ of(seat)[0] }}</option><option v-for="m in of(seat)" :key="m">{{ m }}</option></select></label>
        <Setup :setup="setup(seat)" />
        <p v-if="agent.note" class="quiet">{{ agent.note }}</p>
        <p v-if="!secret" class="quiet">Put one of your Meterhouse keys in place of <code>mh-...</code></p>
        <div class="actions"><button class="button" @click="signOut(seat.name)">Sign out</button></div>
      </template>

      <template v-else>
        <p v-if="seat.problem" class="error" role="alert">{{ seat.problem }}</p>
        <p v-else class="quiet">{{ agent.title }} cannot sign in itself, so Meterhouse keeps your sign-in. Only your own keys can use it.</p>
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
.top h2 { white-space: nowrap; }
.top select { width: auto; min-width: 0; }
.limits { display: grid; gap: 12px; }
.limits > div { display: grid; grid-template-columns: 1fr auto; gap: 4px; }
dd { color: var(--ink-2); font-variant-numeric: tabular-nums; }
.meter { grid-column: 1 / -1; height: 8px; border-radius: 4px; background: var(--accent-wash); overflow: hidden; }
.meter div { height: 100%; border-radius: 4px; background: var(--accent); }
.meter .high { background: var(--bad); }
</style>
