import type { ClientIdentity } from '@/api/client'

export interface ClientIdentityOption {
  value: ClientIdentity
  label: string
  sample: string
}

/** 与后端 `ClientIdentity::user_agent` 保持一致。 */
export const CLIENT_IDENTITY_OPTIONS: ClientIdentityOption[] = [
  { value: 'passthrough', label: '透传调用方', sample: '调用方 Agent 的 User-Agent' },
  { value: 'claude-code', label: 'Claude Code', sample: 'claude-cli/2.1.0 (external, cli)' },
  { value: 'codex', label: 'Codex', sample: 'codex_cli_rs/0.160.0 (Windows 11; x64)' },
  {
    value: 'antigravity',
    label: 'Google Antigravity',
    sample: 'antigravity/hub/2.38.0 (aidev_client; os_type=windows; arch=amd64; cl=1035709027)',
  },
  { value: 'opencode', label: 'OpenCode', sample: 'opencode/1.19.6' },
  { value: 'pi', label: 'Pi', sample: 'pi/1.8.0' },
  { value: 'zcode', label: 'ZCode 桌面客户端', sample: 'ZCode/3.14.3' },
]
