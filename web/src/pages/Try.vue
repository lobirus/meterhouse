<script setup lang="ts">
import { computed, onUnmounted, reactive, ref, watch } from 'vue'
import { api, type Model, type Prompt, type Route } from '../api'
import { useFilters } from '../filters'
import { exactMoney, number, seconds } from '../format'
import type { Option } from '../grid'
import { attempt } from '../state'
import Chips from '../ui/Chips.vue'

interface Turn { who: 'user' | 'assistant'; text: string; note?: string; bad?: boolean }
interface Talk { model: string; turns: Turn[]; stop?: AbortController }

const filters = useFilters()
const options = ref<Option[]>([])
const list = ref<Model[]>([])
const prompts = ref<Prompt[]>([])
const models = ref<string[]>(filters.all('model'))
const talks = reactive<Record<string, Talk>>({})
const text = ref('')
const prompt = ref(filters.one('prompt'))
const instructions = ref('')
const variables = reactive<Record<string, string>>({})
const temperature = ref('')

attempt(async () => {
  const [all, routes, saved] = await Promise.all([api<Model[]>('models'), api<Route[]>('routes'), api<Prompt[]>('prompts')])
  list.value = all
  prompts.value = saved.filter((p, i) => p.name !== saved[i - 1]?.name)
  options.value = [...routes.map((r) => r.name), ...all.filter((m) => m.billing === 'metered').map((m) => m.name)].map((value) => ({ value }))
  if (!models.value.length) models.value = options.value.slice(0, 1).map((o) => o.value)
})
watch(models, (names) => {
  for (const name of names) talks[name] ??= { model: name, turns: [] }
  for (const name in talks) if (!names.includes(name)) { talks[name]!.stop?.abort(); delete talks[name] }
}, { immediate: true })

const chosen = computed(() => prompts.value.find((p) => p.name === prompt.value))
const needed = computed(() => [...new Set([...(chosen.value?.text ?? '').matchAll(/\{\{\s*([\w.-]+)\s*\}\}/g)].map((m) => m[1]!))])
const busy = computed(() => Object.values(talks).some((t) => t.stop))
const stop = () => Object.values(talks).forEach((t) => t.stop?.abort())
onUnmounted(stop)

async function ask(talk: Talk, question: string) {
  talk.turns.push({ who: 'user', text: question }, { who: 'assistant', text: '' })
  const turn = talk.turns.at(-1)!
  const sent = talk.turns.slice(0, -1).filter((t) => !t.bad && t.text).map((t) => ({ role: t.who, content: t.text }))
  const start = performance.now()
  talk.stop = new AbortController()
  try {
    const reply = await fetch('/api/try', {
      method: 'POST', signal: talk.stop.signal, headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        model: talk.model, stream: true, stream_options: { include_usage: true },
        messages: [...(instructions.value ? [{ role: 'system', content: instructions.value }] : []), ...sent],
        ...(temperature.value && { temperature: Number(temperature.value) }),
        ...(chosen.value && { prompt: { id: chosen.value.name, variables: Object.fromEntries(needed.value.map((n) => [n, variables[n] ?? ''])) } }),
      }),
    })
    if (!reply.ok) throw new Error((await reply.json().catch(() => null))?.error?.message ?? `The answer was ${reply.status}`)
    const by = reply.headers.get('x-meterhouse-served-by') ?? ''
    const reader = reply.body!.pipeThrough(new TextDecoderStream()).getReader()
    let [rest, first, usage] = ['', 0, null as null | { prompt_tokens: number; completion_tokens: number }]
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      const lines = (rest + value).split('\n')
      rest = lines.pop()!
      for (const line of lines) {
        if (!line.startsWith('data: {')) continue
        const event = JSON.parse(line.slice(6))
        if (event.error) throw new Error(event.error.message)
        const words = event.choices?.[0]?.delta?.content
        if (words) { first ||= performance.now() - start; turn.text += words }
        usage = event.usage ?? usage
      }
    }
    const price = list.value.find((m) => m.name === by)
    const cost = usage && price?.input_price != null && price.output_price != null && (usage.prompt_tokens * price.input_price + usage.completion_tokens * price.output_price) * 1e3
    turn.note = [
      by !== talk.model && by, first && `starts after ${seconds(first)}`, `takes ${seconds(performance.now() - start)}`,
      usage && `${number(usage.prompt_tokens)} + ${number(usage.completion_tokens)} tokens`, typeof cost === 'number' && exactMoney(cost),
    ].filter(Boolean).join(' · ')
    if (!turn.text) turn.text = 'No text came back.'
  } catch (e) {
    const stopped = (e as Error).name === 'AbortError'
    turn.bad = !stopped
    if (stopped) turn.note = 'Stopped'
    else turn.text = (e as Error).message
  }
  talk.stop = undefined
}
function send() {
  const question = text.value.trim()
  if (!question || busy.value || !models.value.length) return
  text.value = ''
  for (const talk of Object.values(talks)) ask(talk, question)
}
const clear = () => { stop(); for (const talk of Object.values(talks)) talk.turns = [] }
</script>

<template>
  <div class="head">
    <div>
      <h1>Try models</h1>
      <p>Ask several models the same thing. Rules and budgets apply as usual.</p>
    </div>
    <button class="button" :disabled="!Object.values(talks).some((t) => t.turns.length)" @click="clear">Start over</button>
  </div>
  <div class="try">
    <div class="panel padded options">
      <div class="field wide"><span>Models</span><Chips v-model="models" :options="options" label="Models" placeholder="Choose one or more" /></div>
      <label v-if="prompts.length" class="field"><span>Prompt</span><select v-model="prompt"><option value="">None</option><option v-for="p in prompts" :key="p.name">{{ p.name }}</option></select></label>
      <label class="field"><span>Temperature</span><input v-model="temperature" inputmode="decimal" placeholder="Default" /></label>
      <label v-for="name in needed" :key="name" class="field"><span>{{ name }}</span><input v-model="variables[name]" /></label>
      <label class="field whole"><span>Instructions</span><textarea v-model="instructions" rows="2" placeholder="Optional" /></label>
    </div>

    <div class="talks" :style="{ gridTemplateColumns: `repeat(${Math.max(models.length, 1)}, minmax(260px, 1fr))` }">
      <section v-for="talk in talks" :key="talk.model" class="panel">
        <h2>{{ talk.model }}</h2>
        <div v-for="(t, i) in talk.turns" :key="i" class="turn" :class="[t.who, { error: t.bad }]">
          <p>{{ t.text }}<span v-if="talk.stop && i === talk.turns.length - 1" class="faint">…</span></p>
          <small v-if="t.note" class="faint">{{ t.note }}</small>
        </div>
      </section>
    </div>

    <form class="panel ask" @submit.prevent="send">
      <textarea v-model="text" rows="2" aria-label="Message" placeholder="Ask something" @keydown.enter.exact.prevent="send" />
      <button v-if="busy" type="button" class="button" @click="stop">Stop</button>
      <button v-else class="button main" :disabled="!text.trim() || !models.length">Send</button>
    </form>
  </div>
</template>

<style scoped>
.try { display: grid; gap: 12px; }
.options { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 12px 16px; }
.wide { grid-column: span 2; }
.whole { grid-column: 1 / -1; }
.talks { display: grid; gap: 12px; overflow-x: auto; }
section { min-height: 180px; padding: 12px 14px; }
h2 { overflow-wrap: anywhere; }
.turn { margin-top: 12px; }
.turn p { white-space: pre-wrap; overflow-wrap: anywhere; }
.turn.user p { padding: 8px 10px; border-radius: var(--radius); background: var(--accent-wash); }
.turn small { display: block; margin-top: 4px; }
.ask { position: sticky; bottom: 0; display: flex; align-items: end; gap: 8px; padding: 10px; }
</style>
