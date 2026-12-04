export type Role = 'admin' | 'viewer' | 'manager' | 'user'
export interface Me { id: number; email: string; role: Role; team: string | null }
export interface Person extends Me { created_at: string; disabled_at: string | null; joined: boolean; keys: number }
export interface Key {
  prefix: string; email: string; title: string | null; project: string | null; manages: boolean
  created_at: string; expires_at: string | null; revoked_at: string | null; last_used_at: string | null
}
export interface Usage {
  requests: number; errors: number; input_tokens: number; cache_read_tokens: number; cache_write_tokens: number
  output_tokens: number; parts: number[]; cost_nanousd: number; seat_value_nanousd: number; unpriced: number
  p50_ms: number; p95_ms: number; first_byte_ms: number | null; last_used_at: string
}
export interface Named extends Usage { name: string }
export interface Trend extends Named { at: string }
export interface Request {
  id: number; started_at: string; email: string; team: string | null; project: string | null; key: string; tags: string[]; api: string; streamed: boolean
  requested_model: string; provider: string; model: string; billing: 'metered' | 'seat'
  status: number; outcome: 'ok' | 'error' | 'cancelled'; error: string | null; attempts: number; cached: boolean; kept: boolean
  app: string | null; session: string | null; parts: number[] | null
  input_tokens: number | null; cache_read_tokens: number | null; cache_write_tokens: number | null
  output_tokens: number | null; cost_nanousd: number | null; first_byte_ms: number | null; duration_ms: number
}
export interface Provider {
  name: string; title: string; base_url: string; billing: 'metered' | 'seat'
  auth: 'none' | 'bearer' | 'x-api-key' | 'api-key' | 'sign-in' | 'claude-login'
  enabled: boolean; pass: boolean; tools: boolean; built_in: boolean; in_file: boolean; key_in_file: boolean; has_key: boolean
  problem: string | null; failing: boolean; models: number | null
}
export interface Prompt { name: string; version: number; text: string; who: string; at: string }
export interface ToolServer {
  name: string; title: string; problem: string | null
  /** People sign in to it themselves. */
  own_account: boolean; signed_in: boolean
  tools: { name: string; description?: string; inputSchema?: { properties?: Record<string, { type?: string; description?: string }> } }[]
}
export interface Price { input: number; output: number; cache_read: number | null; cache_write: number | null }
export interface Model {
  name: string; provider: string; billing: Provider['billing']; input_price: number | null; output_price: number | null
  price: Price | null; tiers: (Price & { min_prompt_tokens: number })[] | null; own_price: boolean; failing: boolean
  facts: {
    description: string | null; release_date: string | null; status: string | null; reasoning: boolean; tool_call: boolean; open_weights: boolean
    limit: { context: number; output: number }; modalities: { input: string[]; output: string[] }
  } | null
}
export type When = 'any' | 'short' | 'long' | 'pictures' | 'tools' | 'thinking'
export interface Route {
  name: string; targets: string[]; pick: 'order' | 'balance' | 'fastest' | 'cheapest'; weights: number[]; when?: When[]; timeout: number | null; in_file: boolean
}
export interface Team { id: number; name: string; people: number; created_at: string }
export interface AuditEntry { id: number; at: string; who: string; action: string; target: string; details: Record<string, unknown>; address: string | null }
export type Find = 'email' | 'phone' | 'card' | 'iban' | 'ip' | 'ssn' | 'secret'
/** What someone may do. Which fields count depends on `kind`. */
export interface Rule {
  id: number | null; title: string; enabled: boolean; who: string[]; models: string[]; by_manager?: boolean
  kind: 'limit' | 'allow' | 'block' | 'guard' | 'cache' | 'keep'
  measure?: 'cost' | 'tokens' | 'requests' | 'parallel'; amount?: number; per?: 'minute' | 'hour' | 'day' | 'week' | 'month'
  each?: 'together' | 'team' | 'person' | 'project' | 'key'; then?: 'stop' | 'warn' | 'hide' | 'note'
  find?: Find[]; words?: string[]; policy?: string; judge?: string; url?: string; answers?: boolean
  minutes?: number; embed?: string; similar?: number; days?: number
  used?: { name: string; used: number }[]
}
export interface Subscription {
  name: string; title: string; auth: Provider['auth']; sign_in_url: string | null; signed_in: boolean; problem: string | null
}
export type Limits = Record<string, { percent: number; resetsAt?: string }> | null

/** Calls the console API. Throws an error with a message people can read. */
export async function api<T = null>(path: string, method = 'GET', body?: unknown): Promise<T> {
  let reply: Response
  try {
    reply = await fetch(`/api/${path}`, {
      method,
      // Saved even when someone leaves the page right after a change.
      keepalive: path === 'preferences',
      headers: body === undefined ? {} : { 'content-type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    })
  } catch {
    throw new Error('Meterhouse cannot be reached')
  }
  const text = await reply.text()
  if (reply.ok) return JSON.parse(text) as T
  // The session ended, so the sign-in page takes over.
  if (reply.status === 401 && path !== 'login') location.reload()
  let message = `Something went wrong (${reply.status})`
  try {
    message = JSON.parse(text).error ?? message
  } catch {
    // Not JSON, so the status has to do.
  }
  throw new Error(message.charAt(0).toUpperCase() + message.slice(1))
}

export const safe = encodeURIComponent
