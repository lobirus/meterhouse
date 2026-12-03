<script setup lang="ts">
import { onMounted, ref } from 'vue'

defineProps<{ title: string }>()
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()
onMounted(() => dialog.value?.showModal())
</script>

<template>
  <dialog ref="dialog" :aria-label="title" @close="emit('close')">
    <div class="top">
      <h2>{{ title }}</h2>
      <button class="close" aria-label="Close" @click="dialog?.close()">×</button>
    </div>
    <slot />
  </dialog>
</template>

<style scoped>
dialog { width: min(520px, calc(100vw - 24px)); max-height: calc(100vh - 48px); padding: 24px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); color: var(--ink); box-shadow: var(--shadow); }
dialog::backdrop { background: rgb(10 20 23 / 0.45); }
.top { display: flex; align-items: start; justify-content: space-between; gap: 16px; margin-bottom: 16px; }
h2 { font-size: 18px; }
.close { width: 36px; height: 36px; margin: -6px -8px 0 0; border: 0; border-radius: 6px; background: none; color: var(--ink-2); font-size: 22px; line-height: 1; cursor: pointer; }
.close:hover { color: var(--ink); background: var(--sunken); }
</style>
