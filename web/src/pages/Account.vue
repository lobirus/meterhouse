<script setup lang="ts">
import { ref } from 'vue'
import { api } from '../api'
import { attempt, notify } from '../state'
import Modal from '../ui/Modal.vue'

const emit = defineEmits<{ close: [] }>()
const current = ref('')
const next = ref('')

async function save() {
  if (await attempt(() => api('password', 'PUT', { current: current.value, new: next.value }))) {
    notify('Password changed')
    emit('close')
  }
}
</script>

<template>
  <Modal title="Change password" @close="emit('close')">
    <form class="form" @submit.prevent="save">
      <label class="field"><span>Current password</span><input v-model="current" type="password" autocomplete="current-password" required /></label>
      <label class="field">
        <span>New password</span>
        <input v-model="next" type="password" autocomplete="new-password" minlength="10" required />
        <small>At least 10 characters</small>
      </label>
      <div class="actions end"><button class="button main">Change password</button></div>
    </form>
  </Modal>
</template>
