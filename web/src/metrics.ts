import type { Usage } from './api'
import { isoDay, type Step } from './filters'
import type { Column, Type } from './grid'

export interface Metric {
  title: string
  value: (u: Usage) => number
  type: Type
  /** Whether more is better, worse or neither. */
  more?: 'better' | 'worse'
  /** The values of several groups can be added up, so they can be stacked. */
  adds: boolean
}

export const tokens = (u: Usage) => u.input_tokens + u.cache_read_tokens + u.cache_write_tokens + u.output_tokens
const share = (part: number, all: number) => (all ? part / all : 0)
const cached = (u: Usage) => share(u.cache_read_tokens, u.input_tokens + u.cache_read_tokens + u.cache_write_tokens)

export const metrics = {
  cost: { title: 'Cost', value: (u) => u.cost_nanousd, type: 'money', adds: true },
  seats: { title: 'Subscription value', value: (u) => u.seat_value_nanousd, type: 'money', adds: true },
  requests: { title: 'Requests', value: (u) => u.requests, type: 'count', adds: true },
  tokens: { title: 'Tokens', value: tokens, type: 'count', adds: true },
  each: { title: 'Cost per request', value: (u) => share(u.cost_nanousd + u.seat_value_nanousd, u.requests), type: 'price', more: 'worse', adds: false },
  errors: { title: 'Error rate', value: (u) => share(u.errors, u.requests), type: 'percent', more: 'worse', adds: false },
  cached: { title: 'Input from cache', value: cached, type: 'percent', more: 'better', adds: false },
  typical: { title: 'Typical time', value: (u) => u.p50_ms, type: 'time', more: 'worse', adds: false },
  slowest: { title: 'Slowest 5%', value: (u) => u.p95_ms, type: 'time', more: 'worse', adds: false },
} satisfies Record<string, Metric>
export type MetricId = keyof typeof metrics

export const nothing: Usage = {
  requests: 0, errors: 0, input_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, output_tokens: 0, parts: [], cost_nanousd: 0,
  seat_value_nanousd: 0, unpriced: 0, p50_ms: 0, p95_ms: 0, first_byte_ms: null, last_used_at: '',
}

/** Ways to split tokens that every request has. */
export const pieces: Record<string, { title: string; of: (u: Usage) => Record<string, number> }> = {
  kind: { title: 'Kind of token', of: (u) => ({ Input: u.input_tokens, 'Read from cache': u.cache_read_tokens, 'Written to cache': u.cache_write_tokens, Output: u.output_tokens }) },
  part: {
    title: 'What they were for',
    of: (u) => ({ ...filled(u.parts), Answers: u.output_tokens, 'Not known': Math.max(0, tokens(u) - u.output_tokens - u.parts.reduce((a, b) => a + b, 0)) }),
  },
}
/** What an input is made of. */
export const filled = (parts: number[]) => ({ Instructions: parts[0] ?? 0, 'Tool definitions': parts[1] ?? 0, 'Tool results': parts[2] ?? 0, Messages: parts[3] ?? 0 })

/** Columns about usage, for any grid whose rows have some. */
export function usageColumns<R>(usage: (row: R) => Usage | undefined, shown: string[], suffix = ''): Column<R>[] {
  const column = (id: string, title: string, type: Column<R>['type'], value: (u: Usage) => number | string | null, total = false, width = 110): Column<R> => ({
    id, title: id === 'last' ? title : title + suffix, type, width: width + suffix.length * 6, total, hidden: !shown.includes(id),
    value: (row) => { const u = usage(row); return u ? value(u) : null },
  })
  return [
    column('cost', 'Cost', 'money', metrics.cost.value, true),
    column('seats', 'Subscription value', 'money', metrics.seats.value, true, 150),
    column('requests', 'Requests', 'number', metrics.requests.value, true),
    column('failed', 'Failed', 'number', (u) => u.errors, true, 90),
    column('errors', 'Error rate', 'percent', metrics.errors.value),
    column('input', 'Input tokens', 'count', (u) => u.input_tokens, true, 120),
    column('cache_read', 'Cached tokens', 'count', (u) => u.cache_read_tokens, true, 130),
    column('output', 'Output tokens', 'count', (u) => u.output_tokens, true, 130),
    column('tokens', 'Tokens', 'count', tokens, true, 100),
    column('cached', 'Input from cache', 'percent', cached, false, 140),
    column('per_request', 'Cost per request', 'price', (u) => share(u.cost_nanousd + u.seat_value_nanousd, u.requests), false, 140),
    column('per_token', 'Cost per 1M tokens', 'money', (u) => share((u.cost_nanousd + u.seat_value_nanousd) * 1e6, tokens(u)), false, 160),
    column('typical', 'Typical time', 'time', (u) => u.p50_ms, false, 120),
    column('slowest', 'Slowest 5%', 'time', (u) => u.p95_ms, false, 115),
    column('first', 'First words', 'time', (u) => u.first_byte_ms, false, 115),
    column('unpriced', 'Without a price', 'number', (u) => u.unpriced, true, 130),
    column('last', 'Last request', 'date', (u) => u.last_used_at, false, 135),
  ]
}

/** Every hour, day, week or month in a period, under the names the server gives them. */
export function buckets(from: Date, to: Date, step: Step): string[] {
  const at = new Date(from)
  at.setMinutes(0, 0, 0)
  if (step !== 'hour') at.setHours(0)
  if (step === 'week') at.setDate(at.getDate() - ((at.getDay() + 6) % 7))
  if (step === 'month') at.setDate(1)
  const names: string[] = []
  while (at < to) {
    names.push(`${isoDay(at)}T${String(at.getHours()).padStart(2, '0')}:00`)
    if (step === 'hour') at.setTime(+at + 36e5)
    else if (step === 'month') at.setMonth(at.getMonth() + 1)
    else at.setDate(at.getDate() + (step === 'week' ? 7 : 1))
  }
  return names
}
export function bucketTitle(name: string, step: Step, long = false): string {
  const date = new Date(name)
  if (step === 'hour') return date.toLocaleString('en-GB', { weekday: long ? 'short' : undefined, day: long ? 'numeric' : undefined, month: long ? 'short' : undefined, hour: '2-digit', minute: '2-digit' })
  if (step === 'month') return date.toLocaleDateString('en-GB', { month: long ? 'long' : 'short', year: long ? 'numeric' : undefined })
  const day = date.toLocaleDateString('en-GB', { weekday: long && step === 'day' ? 'short' : undefined, day: 'numeric', month: 'short' })
  return long && step === 'week' ? `Week of ${day}` : day
}

// Each name keeps its grey while the page is open, whatever is filtered or sorted.
const greys: Record<string, (string | undefined)[]> = {}
export function colourSlots(by: string, names: string[]): number[] {
  const slots = (greys[by] ??= Array(5).fill(undefined))
  for (const name of names) {
    if (slots.includes(name)) continue
    const free = slots.findIndex((holder) => holder === undefined)
    slots[free >= 0 ? free : slots.findIndex((holder) => !names.includes(holder!))] = name
  }
  return names.map((name) => slots.indexOf(name) + 1)
}
