<script setup lang="ts">
import { ref } from 'vue'
import { api } from '../api'
import { attempt } from '../state'

/** The text of a request and its answer, where a rule keeps it. */
const props = defineProps<{ id: number }>()
const messages = ref<{ role: string; text: string }[]>()

type Json = Record<string, any>
const words = (v: unknown): string => {
  if (typeof v === 'string') return v
  if (Array.isArray(v)) return v.map(words).filter(Boolean).join('\n')
  const o = v as Json | null
  if (!o) return ''
  if (o.type === 'tool_use' || o.type === 'function_call') return `${o.name}(${typeof o.arguments === 'string' ? o.arguments : JSON.stringify(o.input ?? {})})`
  if (o.function) return `${o.function.name}(${o.function.arguments})`
  return words(o.text ?? o.content ?? o.output ?? o.thinking)
}

/** Every protocol streams its answer in its own way. */
function answer(text: string): string {
  if (!/^(event|data|:)/m.test(text.slice(0, 200))) {
    try {
      const j = JSON.parse(text) as Json
      const m = j.choices?.[0]?.message
      return m ? [words(m.content), words(m.tool_calls)].filter(Boolean).join('\n') : words(j.content ?? j.output ?? j.error?.message ?? text)
    } catch {
      return text
    }
  }
  return text.split('\n').filter((l) => l.startsWith('data:')).map((l) => {
    try {
      const e = JSON.parse(l.slice(5)) as Json
      const d = e.choices?.[0]?.delta ?? (typeof e.delta === 'string' ? { text: e.type.includes('output_text') ? e.delta : '' } : e.delta) ?? {}
      const call = d.tool_calls?.[0]?.function
      const tool = e.content_block?.name ? `\n${e.content_block.name} ` : ''
      return tool + (d.content ?? d.text ?? d.partial_json ?? (call ? (call.name ? `\n${call.name} ` : '') + (call.arguments ?? '') : ''))
    } catch {
      return ''
    }
  }).join('')
}

const show = () => attempt(async () => {
  const kept = await api<{ request: string; answer: string } | null>(`requests/${props.id}/text`)
  if (!kept) return (messages.value = [])
  const body = JSON.parse(kept.request) as Json
  const list = (body.messages ?? (Array.isArray(body.input) ? body.input : [{ role: 'user', content: body.input }])) as Json[]
  const system = words(body.system ?? body.instructions)
  messages.value = [
    ...(system ? [{ role: 'system', text: system }] : []),
    ...list.map((m) => ({ role: m.role ?? m.type, text: [words(m.role ? m.content : m), words(m.tool_calls)].filter(Boolean).join('\n') })),
    { role: 'answer', text: answer(kept.answer) },
  ].filter((m) => m.text)
})
</script>

<template>
  <section>
    <h3>Text</h3>
    <button v-if="!messages" type="button" class="button" @click="show">Show the text</button>
    <p v-else-if="!messages.length" class="quiet">The text is no longer kept.</p>
    <article v-for="(m, i) in messages" :key="i" :class="m.role"><h4>{{ m.role }}</h4><pre>{{ m.text }}</pre></article>
  </section>
</template>

<style scoped>
section { margin-top: 18px; padding-top: 14px; border-top: 1px solid var(--line); }
.button { margin-top: 8px; }
article { margin-top: 10px; padding: 8px 10px; border-left: 3px solid var(--line-2); background: var(--sunken); }
article.user, article.answer { border-color: var(--accent); }
h4 { margin: 0 0 4px; font-size: 12px; font-weight: 600; text-transform: capitalize; color: var(--ink-2); }
pre { max-height: 320px; margin: 0; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
