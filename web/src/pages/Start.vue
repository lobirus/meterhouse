<script setup lang="ts">
import { ref } from 'vue'
import { api } from '../api'
import { attempt, state } from '../state'
import Connect from '../ui/Connect.vue'
import ProviderTable from '../ui/ProviderTable.vue'
import Seats from '../ui/Seats.vue'

const steps = state.me?.role === 'admin' ? ['Connect models', 'Connect your apps'] : ['Connect your apps']
const step = ref(0)
const secret = ref('')
const table = ref<{ add: () => void }>()

const createKey = () => attempt(async () => {
  secret.value = (await api<{ key: string }>('keys', 'POST', {})).key
})
</script>

<template>
  <ol v-if="steps.length > 1" class="steps">
    <li v-for="(name, i) in steps" :key="name" :aria-current="i === step ? 'step' : undefined">{{ i + 1 }}. {{ name }}</li>
  </ol>

  <template v-if="steps[step] === 'Connect models'">
    <div class="head">
      <div>
        <h1>Where should your models come from?</h1>
        <p>Connect at least one. You can change this later under Providers.</p>
      </div>
      <div class="actions"><button class="button" @click="table?.add()">Add your own server</button><button class="button main" @click="step++">Continue</button></div>
    </div>
    <ProviderTable ref="table" plain />
  </template>

  <template v-else>
    <div class="head">
      <div>
        <h1>Connect your apps</h1>
        <p>Your apps use a Meterhouse key instead of each provider's own key.</p>
      </div>
      <RouterLink class="button" :class="{ main: secret }" to="/">{{ secret ? 'Finish' : 'Skip for now' }}</RouterLink>
    </div>
    <div class="panel padded key">
      <Connect v-if="secret" :secret="secret" />
      <button v-else class="button main" @click="createKey">Create my key</button>
    </div>
    <Seats title="Your subscriptions" :secret="secret" />
  </template>
</template>

<style scoped>
.steps { display: flex; gap: 24px; margin-bottom: 20px; color: var(--ink-3); font-weight: 500; }
.steps [aria-current] { color: var(--accent); }
.key { max-width: 680px; }
</style>
