import { reactive } from 'vue'
import { api, type Me } from './api'

export const state = reactive({ me: null as Me | null, setup: false, version: '', loaded: false, notice: '' })

export async function loadMe() {
  Object.assign(state, await api<{ me: Me | null; setup: boolean; version: string }>('me'), { loaded: true })
}

let timer = 0
export function notify(text: string) {
  state.notice = text
  clearTimeout(timer)
  timer = window.setTimeout(() => (state.notice = ''), 5000)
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
