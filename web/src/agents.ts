/** What to set in a coding agent so that it uses Meterhouse. */
export interface Setup {
  /** The file it belongs in. Without one, it is for the terminal. */
  file?: string
  code: string
}
interface To {
  url: string
  key: string
  model: string
  /** The subscription it is for. */
  name?: string
  signIn?: string | null
}

export interface Agent {
  id: string
  title: string
  /** For any model. */
  setup: (to: To) => Setup
  /** For a subscription, if that is different. */
  seat?: (to: To) => Setup
  /** How people sign in to a subscription inside the agent. For the others, Meterhouse keeps the sign-in. */
  signsIn?: string
  /** It does not say which session a request belongs to, and subscriptions need that. */
  noSeats?: boolean
  /** What a subscription needs. */
  note?: string
}

const json = (value: unknown) => JSON.stringify(value, null, 2)
const env = (values: Record<string, string>) => Object.entries(values).map(([name, value]) => `export ${name}=${value}`).join('\n')
const yaml = (provider: string, lines: string[]) => ['providers:', `  ${provider}:`, ...lines.map((l) => `    ${l}`)].join('\n')

export const agents: Agent[] = [
  {
    id: 'openai', title: 'OpenAI apps', noSeats: true,
    setup: ({ url, key }) => ({ code: env({ OPENAI_BASE_URL: `${url}/v1`, OPENAI_API_KEY: key }) }),
  },
  {
    id: 'claude', title: 'Claude Code',
    setup: ({ url, key, model }) => ({ code: env({ ANTHROPIC_BASE_URL: url, ANTHROPIC_AUTH_TOKEN: key, ANTHROPIC_MODEL: model }) }),
  },
  {
    id: 'codex', title: 'Codex',
    setup: ({ url, key, model }) => ({
      file: '~/.codex/config.toml',
      code: `model = "${model}"\nmodel_provider = "meterhouse"\n\n[model_providers.meterhouse]\nname = "Meterhouse"\nbase_url = "${url}/v1"\nwire_api = "responses"\nhttp_headers = { Authorization = "Bearer ${key}" }`,
    }),
  },
  {
    id: 'copilot', title: 'Copilot CLI', noSeats: true,
    setup: ({ url, key, model }) => ({ code: env({ COPILOT_PROVIDER_BASE_URL: `${url}/v1`, COPILOT_PROVIDER_API_KEY: key, COPILOT_MODEL: model }) }),
  },
  {
    id: 'hermes', title: 'Hermes',
    setup: ({ url, key, model }) => ({
      file: '~/.hermes/config.yaml',
      code: `model:\n  provider: meterhouse\n  default: ${model}\n${yaml('meterhouse', [`api: ${url}/v1`, `api_key: ${key}`, 'session_affinity_header: x-opencode-session'])}`,
    }),
  },
  {
    id: 'jcode', title: 'jcode', noSeats: true,
    setup: ({ url, key, model }) => ({ code: `echo ${key} | jcode provider add meterhouse --base-url ${url}/v1 --model ${model} --api-key-stdin --set-default` }),
  },
  {
    id: 'malac', title: 'malac',
    setup: ({ url, key }) => ({ code: `echo ${key} | malac provider add meterhouse --base-url ${url}/v1 --api-key-stdin` }),
    signsIn: 'Sign in with your own account in your browser:',
    seat: ({ url, key, name, signIn }) => ({
      code: `echo ${key} | malac provider add ${name} --api-key-stdin --base-url ${url}/${name}/v1 --sign-in ${signIn}\nmalac provider login ${name}`,
    }),
  },
  {
    id: 'omp', title: 'Oh My Pi',
    setup: ({ url, key, model }) => ({
      file: '~/.omp/agent/models.yml',
      code: yaml('meterhouse', [`baseUrl: ${url}/v1`, 'api: openai-completions', `apiKey: ${key}`, 'models:', `  - id: ${model}`]),
    }),
    seat: ({ url, key, name }) => ({ file: '~/.omp/agent/models.yml', code: yaml(name!, [`baseUrl: ${url}/${name}`, `apiKey: ${key}`]) }),
  },
  {
    id: 'openclaw', title: 'OpenClaw', note: 'Needs OpenClaw from December 2026 or newer.',
    setup: ({ url, key, model, name }) => ({
      file: '~/.openclaw/openclaw.json',
      code: json({
        agents: { defaults: { model: { primary: `meterhouse/${model}` } } },
        models: { providers: { meterhouse: {
          baseUrl: `${url}/v1`, apiKey: key, api: 'openai-completions',
          // Older versions refuse to start with this.
          models: [{ id: model, name: model, compat: name ? { sendSessionAffinityHeaders: true } : undefined }],
        } } },
      }),
    }),
  },
  {
    id: 'opencode', title: 'OpenCode',
    setup: ({ url, key, model }) => ({
      file: '~/.config/opencode/opencode.jsonc',
      code: json({ provider: { meterhouse: {
        npm: '@ai-sdk/openai-compatible', name: 'Meterhouse', options: { baseURL: `${url}/v1`, apiKey: key }, models: { [model]: {} },
      } } }),
    }),
    signsIn: 'Run /connect in OpenCode and connect your own account. Then point it here:',
    seat: ({ url, key, name }) => ({
      file: '~/.config/opencode/opencode.jsonc',
      code: json({ provider: { [name!]: { options: { baseURL: `${url}/${name}/v1`, headers: { 'x-meterhouse-key': key } } } } }),
    }),
  },
  {
    id: 'pi', title: 'Pi',
    setup: ({ url, key, model }) => ({
      file: '~/.pi/agent/models.json',
      code: json({ providers: { meterhouse: {
        baseUrl: `${url}/v1`, api: 'openai-completions', apiKey: key, compat: { sendSessionAffinityHeaders: true }, models: [{ id: model }],
      } } }),
    }),
    seat: ({ url, key, name }) => ({ file: '~/.pi/agent/models.json', code: json({ providers: { [name!]: { baseUrl: `${url}/${name}`, apiKey: key } } }) }),
  },
]
