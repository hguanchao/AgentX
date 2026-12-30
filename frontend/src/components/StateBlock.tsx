import { Inbox } from 'lucide-react'
import styles from './StateBlock.module.css'

interface StateBlockProps {
  title: string
  detail: string
  actionLabel?: string
  onAction?: () => void
}

export function StateBlock({ title, detail, actionLabel, onAction }: StateBlockProps) {
  return (
    <div className={`anim ${styles.block}`}>
      <span className={styles.iconWrap} aria-hidden="true">
        <Inbox size={22} strokeWidth={1.7} />
      </span>
      <div className={styles.title}>{title}</div>
      <p className={styles.detail}>{detail}</p>
      {actionLabel && onAction ? (
        <button type="button" className={styles.action} onClick={onAction}>
          {actionLabel}
        </button>
      ) : null}
    </div>
  )
}
