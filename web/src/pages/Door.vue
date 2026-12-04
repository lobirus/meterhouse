<script setup lang="ts">
import { ref } from 'vue'
import { api } from '../api'
import { state } from '../state'
import Copy from '../ui/Copy.vue'
import Mark from '../ui/Mark.vue'

const emit = defineEmits<{ entered: [path: string] }>()
const token = location.hash.slice(1)
const mode = ref<'setup' | 'join' | 'find' | 'login' | 'forgot' | 'sent'>(token && location.pathname === '/setup' ? 'setup' : token && location.pathname === '/join' ? 'join' : state.setup ? 'find' : 'login')
const email = ref('')
const password = ref('')
const problem = ref(new URLSearchParams(location.search).get('problem') ?? '')
if (problem.value) history.replaceState(null, '', location.pathname)
const busy = ref(false)

async function submit() {
  busy.value = true
  problem.value = ''
  try {
    if (mode.value === 'forgot') {
      await api('forgot', 'POST', { email: email.value })
      mode.value = 'sent'
      return (busy.value = false)
    }
    const body = { token, email: email.value, password: password.value }
    await api(mode.value === 'login' ? 'login' : 'accept', 'POST', body)
    const back = location.pathname + location.search
    emit('entered', mode.value === 'login' ? back : '/start')
  } catch (e) {
    problem.value = (e as Error).message
  }
  busy.value = false
}
</script>

<template>
  <main class="door">
    <div class="brand"><Mark />Meterhouse</div>

    <template v-if="mode === 'find'">
      <h1>Open your setup link</h1>
      <p class="quiet">This Meterhouse has no administrator yet. For your safety, the first one needs a link from the computer it runs on. Run one of these there and open the link it shows.</p>
      <h3>Installed on macOS or Ubuntu</h3>
      <Copy text="meterhouse setup" />
      <h3>Docker Compose</h3>
      <Copy text="docker compose exec meterhouse meterhouse setup" />
    </template>

    <template v-else-if="mode === 'sent'">
      <h1>Look at your email</h1>
      <p class="quiet">If {{ email }} has an account here, a link for a new password is on its way.</p>
      <button type="button" class="button" @click="mode = 'login'">Back</button>
    </template>

    <form v-else class="form" @submit.prevent="submit">
      <div>
        <h1>{{ { setup: 'Set up Meterhouse', join: 'Choose a password', login: 'Sign in', forgot: 'Get a new password' }[mode] }}</h1>
        <p v-if="mode === 'setup'" class="quiet">You will be the administrator. Connecting models comes next.</p>
      </div>
      <a v-if="mode === 'login' && state.sso" class="button" :class="{ main: !state.passwords }" href="/api/sso">Continue with {{ state.sso }}</a>
      <template v-if="mode !== 'login' || state.passwords">
      <label v-if="mode !== 'join'" class="field">
        <span>Email</span>
        <input v-model="email" type="email" autocomplete="username" required autofocus />
      </label>
      <label v-if="mode !== 'forgot'" class="field">
        <span>Password</span>
        <input v-model="password" type="password" :autocomplete="mode === 'login' ? 'current-password' : 'new-password'" :minlength="mode === 'login' ? 1 : 10" required />
        <small v-if="mode !== 'login'">At least 10 characters</small>
        <small v-else-if="state.email"><button type="button" class="link" @click="mode = 'forgot'">Forgot your password?</button></small>
        <small v-else>Forgot it? An administrator can send you a new link.</small>
      </label>
      </template>
      <p v-if="problem" class="error" role="alert">
        {{ problem }}
        <button v-if="mode !== 'login' && !state.setup" type="button" class="link" @click="mode = 'login'">Sign in instead</button>
      </p>
      <button v-if="mode !== 'login' || state.passwords" class="button main" :disabled="busy">{{ mode === 'login' ? 'Sign in' : 'Continue' }}</button>
    </form>
  </main>
</template>

<style scoped>
.door { display: grid; gap: 16px; width: min(360px, calc(100vw - 32px)); margin: 0 auto; padding: max(48px, 14vh) 0 48px; }
.brand { display: flex; align-items: center; gap: 8px; margin-bottom: 24px; font-size: 16px; font-weight: 600; letter-spacing: -0.01em; }
h1 + p { margin-top: 6px; }
.button, .field > input { min-height: 38px; }
</style>
