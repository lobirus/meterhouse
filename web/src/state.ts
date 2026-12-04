import { reactive, watch } from 'vue'
import { api, type Me, type Role } from './api'

/** How someone arranged one grid. Only what differs from the normal arrangement is kept. */
export interface Arrangement {
  order?: string[]
  columns?: Record<string, { shown?: boolean; pinned?: boolean; width?: number }>
  /** A column, with a minus in front for the largest first. */
  sort?: string
  size?: number
}
export interface View { name: string; address: string; grid: string; arrangement: Arrangement }
interface Preferences {
  theme?: 'light' | 'dark'
  smallMenu?: boolean
  roomy?: boolean
  /** The column with filters is open, and these of them. */
  filters?: boolean
  facets?: string[]
  /** How wide the panel for details is. */
  panel?: number
  grids?: Record<string, Arrangement>
  views?: Record<string, View[]>
}

export const state = reactive({
  me: null as Me | null, setup: false, version: '', loaded: false,
  /** What the button for single sign-on says, if there is one. */
  sso: null as string | null, passwords: true, email: false, update: null as string | null, notice: '', preferences: {} as Preferences,
})

/** Whether the person has one of these roles. */
export const is = (...roles: Role[]) => !!state.me && roles.includes(state.me.role)

export async function loadMe() {
  Object.assign(state, await api<Pick<typeof state, 'me' | 'setup' | 'version' | 'preferences' | 'sso' | 'passwords' | 'email' | 'update'>>('me'), { loaded: true })
  saved = JSON.stringify(state.preferences)
}

// Preferences follow people to other computers, so they are kept on the server.
let saved = '{}'
let saving = 0
const root = document.documentElement.dataset
// Kept in this browser too, so a page does not start in the other theme.
root.theme = localStorage.theme ?? ''
watch(() => state.preferences, (preferences) => {
  root.theme = localStorage.theme = preferences.theme ?? ''
  clearTimeout(saving)
  saving = window.setTimeout(save, 800)
}, { deep: true })
addEventListener('pagehide', save)
function save() {
  const now = JSON.stringify(state.preferences)
  if (!state.me || now === saved) return
  saved = now
  api('preferences', 'PUT', state.preferences).catch(() => {})
}

let timer = 0
export function notify(text: string, seconds = 5) {
  state.notice = text
  clearTimeout(timer)
  if (seconds) timer = window.setTimeout(() => (state.notice = ''), seconds * 1000)
}

/** Runs an action and shows the problem if it fails. */
export async function attempt(action: () => Promise<unknown>): Promise<boolean> {
  try {
    await action()
    return true
  } catch (e) {
    notify((e as Error).message)
    return false
  }
}
