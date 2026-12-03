<script setup lang="ts">
import { X } from '@lucide/vue'
import { onMounted, ref } from 'vue'

/** A dialog in the middle, or a panel along the side for looking at details next to a list. */
defineProps<{ title: string; side?: boolean }>()
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()
onMounted(() => dialog.value?.showModal())
</script>

<template>
  <dialog ref="dialog" :class="{ side }" :aria-label="title" @close="emit('close')" @pointerdown.self="side && dialog?.close()">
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
dialog { width: min(520px, calc(100vw - 24px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: 6px; background: var(--surface); color: var(--ink); box-shadow: var(--shadow); }
dialog::backdrop { background: rgb(10 16 25 / 0.5); }
.side { width: min(480px, 100vw); height: 100vh; max-height: none; margin: 0 0 0 auto; border-width: 0 0 0 1px; border-radius: 0; }
.side::backdrop { background: rgb(10 16 25 / 0.25); }
.box { min-height: 100%; padding: 20px; }
.top { display: flex; align-items: start; justify-content: space-between; gap: 16px; margin-bottom: 14px; }
h2 { font-size: 16px; }
.top .icon { margin: -2px -4px 0 0; }
</style>
