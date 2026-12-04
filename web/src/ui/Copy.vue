<script setup lang="ts">
import { ref } from 'vue'

const props = defineProps<{ text: string; label?: string }>()
const box = ref<HTMLElement>()
const copied = ref(false)

async function copy() {
  try {
    await navigator.clipboard.writeText(props.text)
    copied.value = true
    setTimeout(() => (copied.value = false), 2000)
  } catch {
    // Browsers only allow copying over HTTPS or on this computer, so select the text instead.
    getSelection()?.selectAllChildren(box.value!)
  }
}
</script>

<template>
  <div class="copy">
    <pre ref="box">{{ text }}</pre>
    <button class="button" type="button" @click="copy">{{ copied ? 'Copied' : (label ?? 'Copy') }}</button>
  </div>
</template>

<style scoped>
.copy { display: flex; align-items: start; gap: 8px; padding: 8px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--page); }
pre { flex: 1; min-width: 0; margin: 0; padding: 7px 6px; white-space: pre-wrap; overflow-wrap: anywhere; }
</style>
