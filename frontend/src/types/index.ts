export type ViewId =
  | 'providers'
  | 'agents'
  | 'gateway'
  | 'sessions'
  | 'usage'
  | 'fingerprint'
  | 'security'
  | 'settings'

export type Protocol = 'openai' | 'responses' | 'anthropic' | 'gemini'

export type ThemeMode = 'system' | 'light' | 'dark'

export interface Provider {
  id: string
  name: string
  protocol: Protocol
  baseUrl: string
  models: number
  enabled: boolean
  accent: string
}