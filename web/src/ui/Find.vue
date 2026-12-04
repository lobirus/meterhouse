<script setup lang="ts">
import { Search } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { api, type Key, type Model, type Person } from '../api'
import { is } from '../state'

/** Jumps to a page, person, key or model from anywhere. */
const props = defineProps<{ pages: { path: string; title: string }[]; small?: boolean }>()
const router = useRouter()
const dialog = ref<HTMLDialogElement>()
const text = ref('')
const at = ref(0)
interface Found { title: string; kind: string; to: string | { path: string; query: Record<string, string> } }
const things = ref<Found[]>([])

async function open() {
  if (dialog.value?.open) return
  text.value = ''
  at.value = 0
  dialog.value?.showModal()
  const search = (path: string, search: string) => ({ path, query: { search } })
  const [models, keys, people] = await Promise.all([
    api<Model[]>('models'), api<Key[]>('keys'), is('user') ? [] : api<Person[]>('people'),
  ]).catch(() => [[], [], []] as [Model[], Key[], Person[]])
  things.value = [
    ...people.map((p) => ({ title: p.email, kind: 'Person', to: search('/people', p.email) })),
    ...keys.map((k) => ({ title: `${k.prefix}… ${k.project ?? ''}`, kind: 'Key', to: search('/keys', k.prefix) })),
    ...models.map((m) => ({ title: m.name, kind: 'Model', to: search('/models', m.name) })),
  ]
}
const found = computed(() => {
  const words = text.value.toLowerCase().split(/\s+/)
  const pages: Found[] = props.pages.map((p) => ({ title: p.title, kind: 'Page', to: p.path }))
  return [...pages, ...(text.value ? things.value : [])].filter((f) => words.every((w) => `${f.title} ${f.kind}`.toLowerCase().includes(w))).slice(0, 12)
})
function go(f?: Found) {
  if (!f) return
  dialog.value?.close()
  router.push(f.to)
}
const key = (e: KeyboardEvent) => {
  if (e.key.toLowerCase() !== 'k' || !(e.metaKey || e.ctrlKey)) return
  e.preventDefault()
  open()
}
onMounted(() => document.addEventListener('keydown', key))
onUnmounted(() => document.removeEventListener('keydown', key))
const mac = navigator.platform.startsWith('Mac')
</script>

<template>
  <button type="button" class="find" :class="{ small }" title="Find a page, person, key or model" @click="open"><Search :size="16" /><span>Find</span><kbd>{{ mac ? '⌘' : 'Ctrl ' }}K</kbd></button>
  <Teleport to="body">
    <dialog ref="dialog" aria-label="Find" @pointerdown.self="dialog?.close()">
      <input v-model="text" type="search" placeholder="Find a page, person, key or model" aria-label="Find" autofocus @input="at = 0" @keydown.down.prevent="at = Math.min(at + 1, found.length - 1)" @keydown.up.prevent="at = Math.max(at - 1, 0)" @keydown.enter.prevent="go(found[at])" />
      <div class="list">
        <button v-for="(f, i) in found" :key="f.kind + f.title" type="button" class="item" :class="{ on: i === at }" @click="go(f)"><span>{{ f.title }}</span><small>{{ f.kind }}</small></button>
        <p v-if="!found.length" class="quiet">Nothing found</p>
      </div>
    </dialog>
  </Teleport>
</template>

<style scoped>
.find { display: flex; flex: none; align-items: center; gap: 8px; width: 100%; height: 32px; padding: 0 8px; border: 1px solid var(--line-2); border-radius: var(--radius); background: var(--surface); color: var(--ink-2); text-align: left; cursor: pointer; transition: border-color var(--ease); }
.find:hover { border-color: var(--ink-3); }
.find svg { flex: none; }
kbd { margin-left: auto; color: var(--ink-3); font: inherit; font-size: 12px; }
@media (min-width: 861px) { .small :is(span, kbd) { display: none; } }
dialog { width: min(560px, calc(100vw - 24px)); margin-top: 12vh; padding: 0; border: 1px solid var(--line-2); border-radius: var(--radius); background: var(--surface); color: var(--ink); overflow: hidden; }
dialog::backdrop { background: var(--backdrop); }
dialog input:not([type='x']) { min-height: 48px; padding: 0 16px; border: 0; border-bottom: 1px solid var(--line); border-radius: 0; font-size: 16px; outline: none; }
.list { padding: 4px; }
.item { padding: 0 12px; }
.item span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.item.on { background: var(--fill-2); }
p { padding: 12px; }
</style>
