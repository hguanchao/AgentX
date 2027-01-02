import type { LucideIcon } from 'lucide-react'
import { Activity, Bot, Boxes, Fingerprint, MessagesSquare, Server, ShieldCheck, SlidersHorizontal } from 'lucide-react'
import { Logo } from '@/components/Logo'
import { VIEWS, VIEW_SHORTCUT_ORDER } from '@/constants/views'
import { useToast } from '@/ui'
import type { ViewId } from '@/types'
import { copyText } from '@/utils/clipboard'
import styles from './Sidebar.module.css'

const NAV_ICONS: Record<ViewId, LucideIcon> = {
  providers: Boxes,
  agents: Bot,
  gateway: Server,
  sessions: MessagesSquare,
  usage: Activity,
  fingerprint: Fingerprint,
  security: ShieldCheck,
  settings: SlidersHorizontal,
}

const NAV_GROUPS: { label: string; views: ViewId[] }[] = [
  { label: '工作台', views: ['providers', 'agents'] },
  { label: '运行', views: ['gateway', 'sessions', 'usage', 'fingerprint', 'security'] },
  { label: '系统', views: ['settings'] },
]

interface SidebarProps {
  activeView: ViewId
  onNavigate: (view: ViewId) => void
  online?: boolean
  address?: string
  providerCount?: number
}

export function Sidebar({
  activeView,
  onNavigate,
  online = true,
  address = '127.0.0.1:3426',
  providerCount = 0,
}: SidebarProps) {
  const { showToast } = useToast()
  const addressUrl = `http://${address}`
  const shortcutFor = (view: ViewId): string => {
    if (view === 'settings') return 'Ctrl+,'
    const index = VIEW_SHORTCUT_ORDER.indexOf(view)
    return index >= 0 ? `Ctrl+${index + 1}` : ''
  }
  const handleCopyAddress = async () => {
    const ok = await copyText(addressUrl)
    if (ok) showToast('success', `监听地址已复制：${addressUrl}`)
    else showToast('error', '复制监听地址失败：剪贴板不可用')
  }

  return (
    <aside className={styles.sidebar}>
      <div className={styles.brand}>
        <Logo className={styles.logo} />
        <div className={styles.brandText}>
          <span className={styles.name}>
            Agent<em>X</em>
          </span>
          <span className={styles.tagline}>本地 AI 网关</span>
        </div>
      </div>

      {NAV_GROUPS.map((group) => (
        <div key={group.label} className={styles.navGroup}>
          <div className={styles.navLabel}>{group.label}</div>
          <nav className={styles.nav} aria-label={`${group.label}导航`}>
            {group.views.map((view) => {
              const meta = VIEWS[view]
              const Icon = NAV_ICONS[view]
              const active = view === activeView
              const className = active ? `${styles.navItem} ${styles.active}` : styles.navItem
              const shortcut = shortcutFor(view)

              return (
                <button
                  key={view}
                  type="button"
                  className={className}
                  title={shortcut ? `${meta.label}（${shortcut}）` : meta.label}
                  aria-keyshortcuts={shortcut || undefined}
                  aria-current={active ? 'page' : undefined}
                  onClick={() => onNavigate(view)}
                >
                  <Icon size={18} strokeWidth={1.8} aria-hidden="true" />
                  <span>{meta.label}</span>
                  {view === 'providers' && providerCount > 0 ? (
                    <span className={styles.badge}>{providerCount}</span>
                  ) : null}
                </button>
              )
            })}
          </nav>
        </div>
      ))}

      <div className={styles.status}>
        <div className={styles.statusRow}>
          <span className={styles.dot} data-online={online} aria-hidden="true" />
          <span>{online ? '网关运行中' : '网关未连接'}</span>
        </div>
        <button
          type="button"
          className={styles.addressBlock}
          title={`点击复制 ${addressUrl}`}
          aria-label={`复制监听地址 ${addressUrl}`}
          onClick={() => void handleCopyAddress()}
        >
          <span className={styles.addressLabel}>监听地址</span>
          <span className={styles.addr}>{addressUrl}</span>
        </button>
      </div>
    </aside>
  )
}
