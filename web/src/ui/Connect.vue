<script setup lang="ts">
import { computed, ref } from 'vue'
import { api, type Model, type Route } from '../api'
import { attempt } from '../state'
import Copy from './Copy.vue'

/** How to use a key that was just created. */
const props = defineProps<{ secret: string }>()
const url = location.origin
const app = ref<'openai' | 'claude' | 'malac'>('openai')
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

const setup = computed(() => ({
  openai: `OPENAI_BASE_URL=${url}/v1\nOPENAI_API_KEY=${props.secret}`,
  claude: `export ANTHROPIC_BASE_URL=${url}\nexport ANTHROPIC_AUTH_TOKEN=${props.secret}\nexport ANTHROPIC_MODEL=${model.value || 'provider/model'}`,
  malac: `echo ${props.secret} | malac provider add meterhouse --base-url ${url}/v1 --api-key-stdin`,
})[app.value])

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
      <div class="tabs">
        <button type="button" :aria-pressed="app === 'openai'" @click="app = 'openai'">OpenAI apps</button>
        <button type="button" :aria-pressed="app === 'claude'" @click="app = 'claude'">Claude Code</button>
        <button type="button" :aria-pressed="app === 'malac'" @click="app = 'malac'">malac</button>
      </div>
      <Copy :text="setup" />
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
h3 + *, .tabs + * { margin-top: 8px; }
h3 + p { margin: 2px 0 8px; }
.try { display: flex; gap: 8px; }
.answer { margin-top: 8px; padding: 10px 12px; border-radius: 8px; background: var(--accent-wash); }
</style>
