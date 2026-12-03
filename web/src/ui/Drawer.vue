<script setup lang="ts">
import { X } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { state } from '../state'

/** A panel for details, beside the page. The page stays usable, and people choose how wide the panel is. */
defineProps<{ title: string }>()
const emit = defineEmits<{ close: [] }>()

const NORMAL = 440
const width = computed(() => state.preferences.panel ?? NORMAL)
const set = (w: number) => (state.preferences.panel = Math.round(Math.max(320, Math.min(w, innerWidth * 0.7))))
function resize(e: PointerEvent) {
  const start = width.value + e.clientX
  const edge = e.currentTarget as HTMLElement
  edge.setPointerCapture(e.pointerId)
  edge.onpointermove = (m) => set(start - m.clientX)
  edge.onpointerup = edge.onpointercancel = () => (edge.onpointermove = null)
}

const panel = ref<HTMLElement>()
const before = document.activeElement as HTMLElement | null
const escape = (e: KeyboardEvent) => e.key === 'Escape' && !e.defaultPrevented && !document.querySelector('dialog[open]') && emit('close')
onMounted(() => {
  const field = panel.value?.querySelector<HTMLElement>('form :is(input, select):enabled')
  ;(field ?? panel.value)?.focus()
  addEventListener('keydown', escape)
})
onUnmounted(() => {
  removeEventListener('keydown', escape)
  before?.focus()
})
</script>

<template>
  <Teleport defer to="#beside">
    <aside ref="panel" tabindex="-1" :aria-label="title" :style="{ width: `${width}px` }">
      <div
        class="edge" role="separator" aria-orientation="vertical" aria-label="Width of this panel" :aria-valuenow="width" tabindex="0" title="Drag to resize"
        @pointerdown.prevent="resize" @dblclick="set(NORMAL)" @keydown.left.prevent="set(width + 24)" @keydown.right.prevent="set(width - 24)"
      />
      <div class="box">
        <div class="top">
          <h2>{{ title }}</h2>
          <button type="button" class="icon" aria-label="Close" title="Close (Esc)" @click="emit('close')"><X :size="18" /></button>
        </div>
        <slot />
      </div>
    </aside>
  </Teleport>
</template>

<style scoped>
aside { position: relative; height: 100%; max-width: 100vw; border-left: 1px solid var(--line); background: var(--surface); }
aside:focus { outline: none; }
.box { height: 100%; padding: 18px 20px 32px; overflow-y: auto; }
.edge { position: absolute; z-index: 1; top: 0; bottom: 0; left: -4px; width: 8px; cursor: col-resize; touch-action: none; }
.edge::after { content: ''; position: absolute; inset: 0 3px; }
.edge:hover::after, .edge:active::after, .edge:focus-visible::after { background: var(--accent); }
.edge:focus-visible { outline: none; }
.top { display: flex; align-items: start; justify-content: space-between; gap: 16px; margin-bottom: 14px; }
h2 { font-size: 16px; overflow-wrap: anywhere; }
.top .icon { flex: none; margin: -2px -4px 0 0; }
@media (max-width: 1100px) { aside { box-shadow: var(--shadow); } }
@media (max-width: 860px) { aside { width: 100vw !important; border: 0; } .edge { display: none; } }
</style>
