const dollars = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' })
const short = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 })
const full = new Intl.NumberFormat('en-US')

export function money(nano: number): string {
  const value = nano / 1e9
  if (value > 0 && value < 0.01) return '<$0.01'
  return value >= 10_000 ? `$${short.format(value)}` : dollars.format(value)
}

/** Every digit that matters, for single requests. */
export function exactMoney(nano: number): string {
  const value = nano / 1e9
  return value === 0 || value >= 1 ? dollars.format(value) : `$${Number(value.toPrecision(2)).toFixed(6).replace(/0+$/, '')}`
}

export const count = (n: number) => (n < 10_000 ? full.format(n) : short.format(n))

export const day = (iso: string) =>
  new Date(`${iso}T00:00`).toLocaleDateString('en-GB', { day: 'numeric', month: 'short' })

export function ago(iso: string | null): string {
  if (!iso) return 'Never'
  const minutes = Math.floor((Date.now() - Date.parse(iso)) / 60_000)
  if (minutes < 1) return 'Just now'
  if (minutes < 60) return `${minutes} min ago`
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)} h ago`
  return new Date(iso).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' })
}

export const seconds = (ms: number) => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`)
