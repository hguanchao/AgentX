import type { Protocol } from '@/types'

export const PROTOCOL_LABELS: Record<Protocol, string> = {
  openai: 'OpenAI Chat',
  responses: 'Responses',
  anthropic: 'Anthropic',
  gemini: 'Gemini',
}

export const PROTOCOL_ORDER: Protocol[] = ['openai', 'responses', 'anthropic', 'gemini']