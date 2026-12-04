import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { api, type Named } from './api'
import type { Field, Option } from './grid'
import { is } from './state'

/** Filters live in the address, so what someone sees can be shared, bookmarked and saved as a view. */
export function useFilters() {
  const route = useRoute()
  const router = useRouter()
  return {
    all: (id: string) => [route.query[id]].flat().filter((v) => v != null) as string[],
    one: (id: string) => ([route.query[id]].flat()[0] ?? '') as string,
    set(changes: Record<string, string | string[] | undefined>) {
      const query = { ...route.query, ...changes }
      for (const id in query) if (!query[id]?.length) delete query[id]
      return router.replace({ query })
    },
  }
}

const DAY = 864e5
export const PERIODS: Record<string, string> = {
  '1d': 'Last 24 hours', '7d': 'Last 7 days', '30d': 'Last 30 days', '90d': 'Last 90 days', '365d': 'Last 12 months',
  month: 'This month', 'last-month': 'Last month',
}
export type Step = 'hour' | 'day' | 'week' | 'month'

const midnight = (date: Date | number, days = 0) => {
  const d = new Date(date)
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days)
}
/** A local date as it is written in the address, such as 2026-12-03. */
export const isoDay = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
const short = (d: Date) => d.toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: d.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' })

/** The period in the address, and the equally long one before it. */
function readPeriod(id: string, from: string, to: string, now: Date) {
  let [start, end, title] = [midnight(now, -29), now, PERIODS[id] ?? PERIODS['30d']!]
  if (from && to) {
    ;[start, end] = [new Date(`${from}T00:00`), midnight(new Date(`${to}T00:00`), 1)]
    title = from === to ? short(start) : `${short(start)} – ${short(midnight(end, -1))}`
    if (end > now) end = now
  } else if (id === '1d') start = new Date(+now - DAY)
  else if (id === 'month') start = new Date(now.getFullYear(), now.getMonth(), 1)
  else if (id === 'last-month') [start, end] = [new Date(now.getFullYear(), now.getMonth() - 1, 1), new Date(now.getFullYear(), now.getMonth(), 1)]
  else if (PERIODS[id]) start = midnight(now, 1 - parseInt(id))
  const days = Math.max(1, Math.ceil((+end - +start) / DAY))
  const before = { from: id === '1d' && !from ? new Date(+start - DAY) : midnight(start, -days), to: new Date(+end - days * DAY) }
  return { from: start, to: end, before, days, title, open: end === now }
}

/** What requests can be filtered by, and the question to ask the server. */
export function useReport() {
  const filters = useFilters()
  const now = ref(new Date())
  const period = computed(() => readPeriod(filters.one('period'), filters.one('from'), filters.one('to'), now.value))
  const lists: [string, string][] = [
    ['outcome', 'Result'], ['error', 'Problem'], ['model', 'Model'], ['asked', 'Asked for'], ['provider', 'Provider'],
    ...(is('user') ? [] : [['user', 'Person'] as [string, string]]),
    ...(is('admin', 'viewer') ? [['team', 'Team'] as [string, string]] : []),
    ['project', 'Project'], ['key', 'Key'], ['app', 'App'], ['session', 'Conversation'], ['tag', 'Tag'], ['billing', 'Billing'], ['api', 'API'],
  ]
  const amounts: [string, string, string, number][] = [
    ['min_cost', 'Cost at least', '$', 1e9], ['min_tokens', 'Tokens at least', '', 1], ['min_duration', 'Time at least', 'seconds', 1000],
  ]

  /** The part of the address that says which requests to look at. */
  function query(extra: Record<string, string | number> = {}, range = period.value, without = '') {
    const q = new URLSearchParams({ from: range.from.toISOString() })
    // Without an end, new requests show up as they come in.
    if (!range.open) q.set('to', range.to.toISOString())
    for (const [id] of lists) if (id !== without) for (const v of filters.all(id)) q.append(id, v)
    for (const [id, , , scale] of amounts) if (+filters.one(id)) q.set(id, String(Math.round(+filters.one(id) * scale)))
    if (filters.one('search')) q.set('search', filters.one('search'))
    for (const [id, v] of Object.entries(extra)) q.set(id, String(v))
    return q.toString()
  }

  const fields: Field[] = [
    ...lists.map(([id, title]) => ({
      id, title,
      // Only what the other filters leave over, so nobody picks something that is not there.
      options: async (): Promise<Option[]> =>
        (await api<Named[]>(`usage?${query({ by: id }, undefined, id)}`)).map((r) => ({ value: r.name, title: label(r.name), count: r.requests })),
    })),
    ...amounts.map(([id, title, unit]) => ({ id, title, unit })),
  ]
  return { filters, period, query, fields, renew: () => (now.value = new Date()) }
}

const labels: Record<string, string> = {
  '(none)': 'None', metered: 'Pay per use', seat: 'Subscription', ok: 'Done', error: 'Failed', cancelled: 'Cancelled',
  chat: 'Chat Completions', messages: 'Messages', responses: 'Responses', embeddings: 'Embeddings', completions: 'Completions', moderations: 'Moderations',
  images: 'Images', image_edits: 'Image edits', speech: 'Speech', transcriptions: 'Transcription', translations: 'Translation', rerank: 'Reranking',
  realtime: 'Realtime', tools: 'Tools', other: 'Other',
  admin: 'Administrator', viewer: 'Viewer', manager: 'Manager', user: 'User',
}
export const label = (value: string) => labels[value] ?? value

/** The question for everything in the last 30 days. */
export const lastMonth = () => `from=${encodeURIComponent(midnight(Date.now(), -29).toISOString())}`
