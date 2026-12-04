<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'

defineProps<{ title?: string; right?: boolean; up?: boolean; quiet?: boolean }>()
const emit = defineEmits<{ open: [] }>()
const root = ref<HTMLElement>()
const opened = ref(false)
const button = ref<HTMLElement>()
const close = () => (opened.value = false)
const open = () => (opened.value = true)
function press() {
  if (!opened.value) emit('open')
  opened.value = !opened.value
}
defineExpose({ open, close })

function escape(e: Event) {
  if (!opened.value) return
  e.stopPropagation()
  close()
  button.value?.focus()
}
/** The arrow keys go through the choices. */
function step(e: KeyboardEvent, by: number) {
  if ((e.target as HTMLElement).matches('select, textarea, [type=date], [type=number]') || !opened.value) return
  const all = [...root.value!.querySelectorAll<HTMLElement>('.pop :is(button, input, a, select):enabled, .pop a')].filter((x) => x.offsetParent)
  if (!all.length) return
  e.preventDefault()
  all[(all.indexOf(document.activeElement as HTMLElement) + by + all.length) % all.length]!.focus()
}

const outside = (e: Event) => root.value?.contains(e.target as Node) || close()
onMounted(() => document.addEventListener('pointerdown', outside))
onUnmounted(() => document.removeEventListener('pointerdown', outside))
</script>

<template>
  <div ref="root" class="menu" @keydown.esc="escape" @keydown.down="step($event, 1)" @keydown.up="step($event, -1)">
    <button ref="button" type="button" :class="quiet ? 'icon' : 'button'" :aria-expanded="opened" :aria-label="title" :title="title" @click="press">
      <slot name="button" />
    </button>
    <div v-if="opened" class="pop" :class="{ right, up }"><slot :close="close" /></div>
  </div>
</template>

<style scoped>
.menu { position: relative; display: inline-flex; }
.pop { position: absolute; z-index: 20; top: calc(100% + 4px); left: 0; min-width: 220px; max-width: calc(100vw - 24px); max-height: min(480px, 70vh); overflow-y: auto; padding: 4px; border: 1px solid var(--line-2); border-radius: var(--radius); background: var(--surface); color: var(--ink); }
.pop.right { left: auto; right: 0; }
.pop.up { top: auto; bottom: calc(100% + 4px); }
</style>
