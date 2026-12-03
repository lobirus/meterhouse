<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'

defineProps<{ title?: string; right?: boolean; quiet?: boolean }>()
const emit = defineEmits<{ open: [] }>()
const root = ref<HTMLElement>()
const opened = ref(false)
const close = () => (opened.value = false)
const open = () => (opened.value = true)
function press() {
  if (!opened.value) emit('open')
  opened.value = !opened.value
}
defineExpose({ open, close })

const outside = (e: Event) => root.value?.contains(e.target as Node) || close()
onMounted(() => document.addEventListener('pointerdown', outside))
onUnmounted(() => document.removeEventListener('pointerdown', outside))
</script>

<template>
  <div ref="root" class="menu" @keydown.esc.stop="close">
    <button type="button" :class="quiet ? 'icon' : 'button'" :aria-expanded="opened" :aria-label="title" :title="title" @click="press">
      <slot name="button" />
    </button>
    <div v-if="opened" class="pop" :class="{ right }"><slot :close="close" /></div>
  </div>
</template>

<style scoped>
.menu { position: relative; display: inline-flex; }
.pop { position: absolute; z-index: 20; top: calc(100% + 4px); left: 0; min-width: 220px; max-width: calc(100vw - 24px); max-height: min(480px, 70vh); overflow-y: auto; padding: 6px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); color: var(--ink); box-shadow: var(--shadow); }
.pop.right { left: auto; right: 0; }
</style>
