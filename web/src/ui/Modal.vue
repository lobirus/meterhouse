<script setup lang="ts">
import { X } from '@lucide/vue'
import { onMounted, ref } from 'vue'

/** For short forms and questions. Details belong in a Drawer. */
defineProps<{ title: string }>()
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()
onMounted(() => dialog.value?.showModal())
</script>

<template>
  <dialog ref="dialog" :aria-label="title" @close="emit('close')">
    <div class="box">
      <div class="top">
        <h2>{{ title }}</h2>
        <button class="icon" aria-label="Close" @click="dialog?.close()"><X :size="18" /></button>
      </div>
      <slot />
    </div>
  </dialog>
</template>

<style scoped>
dialog { width: min(520px, calc(100vw - 24px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line-2); border-radius: var(--radius); background: var(--surface); color: var(--ink); }
dialog::backdrop { background: var(--backdrop); }
.box { min-height: 100%; padding: 24px; }
.top { display: flex; align-items: start; justify-content: space-between; gap: 16px; margin-bottom: 14px; }
h2 { font-size: 16px; }
.top .icon { margin: -2px -4px 0 0; }
</style>
