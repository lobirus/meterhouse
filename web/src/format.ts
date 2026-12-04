const dollars = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' })
const short = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 })
const full = new Intl.NumberFormat('en-US')

/** Amounts are stored in billionths of a dollar. */
export function money(nano: number): string {
  const value = nano / 1e9
  if (value > 0 && value < 0.01) return '<$0.01'
  return value >= 100_000 ? `$${short.format(value)}` : dollars.format(value)
}

/** Every digit that matters, for single requests and prices. */
export function exactMoney(nano: number): string {
  const value = nano / 1e9
  if (value === 0 || value >= 1) return dollars.format(value)
  return `$${Number(value.toPrecision(2)).toFixed(6).replace(/(\.\d\d\d*?)0+$/, '$1')}`
}

export const number = (n: number) => full.format(n)
export const count = (n: number) => (n < 10_000 ? full.format(Math.round(n)) : short.format(n))
export const percent = (n: number) => `${(n * 100).toFixed(n && Math.abs(n) < 0.1 ? 1 : 0)}%`
export const seconds = (ms: number) => (ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`)

export const dateTime = (iso: string) => {
  const date = new Date(iso)
  const year = date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric'
  return date.toLocaleString('en-GB', { day: 'numeric', month: 'short', year, hour: '2-digit', minute: '2-digit', second: '2-digit' })
}

export function ago(iso: string | null): string {
  if (!iso) return 'Never'
  const minutes = Math.floor((Date.now() - Date.parse(iso)) / 60_000)
  if (minutes < 1) return 'Just now'
  if (minutes < 60) return `${minutes} min ago`
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)} h ago`
  return new Date(iso).toLocaleString('en-GB', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit', year: minutes > 250 * 1440 ? 'numeric' : undefined })
}
