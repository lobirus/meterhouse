<script setup lang="ts">
import { computed, ref } from 'vue'
import { agents } from '../agents'
import { api, type Model, type Route } from '../api'
import { attempt } from '../state'
import Copy from './Copy.vue'
import Setup from './Setup.vue'

/** How to use a key that was just created. */
const props = defineProps<{ secret: string }>()
const url = location.origin
const app = ref(agents[0]!)
const models = ref<string[]>([])
const model = ref('')
const answer = ref('')
const busy = ref(false)

attempt(async () => {
  const [all, routes] = await Promise.all([api<Model[]>('models'), api<Route[]>('routes')])
  // Subscriptions are for coding agents, not for a test from a web page.
  const usable = all.filter((m) => m.billing !== 'seat').map((m) => m.name)
  models.value = [...routes.filter((r) => r.targets.every((t) => usable.includes(t))).map((r) => r.name), ...usable]
  model.value = models.value[0] ?? ''
})

const setup = computed(() => app.value.setup({ url, key: props.secret, model: model.value || 'provider/model' }))

async function test() {
  busy.value = true
  answer.value = ''
  try {
    const reply = await fetch('/v1/chat/completions', {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: `Bearer ${props.secret}` },
      body: JSON.stringify({ model: model.value, messages: [{ role: 'user', content: 'Say hello in one short sentence.' }] }),
    })
    const body = await reply.json()
    answer.value = reply.ok ? body.choices[0].message.content : body.error.message
  } catch {
    answer.value = 'No answer came back'
  }
  busy.value = false
}
</script>

<template>
  <div class="form">
    <div>
      <h3>Your key</h3>
      <p class="quiet small">Save it now. It is not shown again.</p>
      <Copy :text="secret" label="Copy key" />
    </div>
    <div>
      <h3>Connect an app</h3>
      <select v-model="app" aria-label="App"><option v-for="a in agents" :key="a.id" :value="a">{{ a.title }}</option></select>
      <Setup :setup="setup" />
    </div>
    <div v-if="models.length">
      <h3>Try it</h3>
      <div class="try">
        <select v-model="model" aria-label="Model"><option v-for="m in models" :key="m">{{ m }}</option></select>
        <button type="button" class="button" :disabled="busy" @click="test">{{ busy ? 'Waiting…' : 'Say hello' }}</button>
      </div>
      <p v-if="answer" class="answer" role="status">{{ answer }}</p>
    </div>
  </div>
</template>

<style scoped>
h3 + *, select + * { margin-top: 8px; }
.try select + * { margin: 0; }
h3 + p { margin: 2px 0 8px; }
.try { display: flex; gap: 8px; }
.answer { margin-top: 8px; padding: 10px 12px; border-radius: var(--radius); background: var(--fill-2); }
</style>
