import type { ReactNode } from 'react'
import { cx } from './cx'
import styles from './StateView.module.css'

export type StateViewSize = 'sm' | 'md'
export type StateViewTone = 'neutral' | 'accent' | 'danger'

export interface StateViewProps {
  /** 图标节点；loading 时由内置加载指示器替代。 */
  icon?: ReactNode
  title: ReactNode
  description?: ReactNode
  /** 主操作区（按钮组）。 */
  actions?: ReactNode
  /** sm 用于卡片/表格内占位，md 用于整页或独立面板占位。 */
  size?: StateViewSize
  tone?: StateViewTone
  loading?: boolean
  className?: string
  children?: ReactNode
}

/** 统一的空状态、加载态与错误占位，用于替代各页面自行拼装的占位块。 */
export function StateView({
  icon,
  title,
  description,
  actions,
  size = 'md',
  tone = 'neutral',
  loading = false,
  className,
  children,
}: StateViewProps) {
  return (
    <div
      className={cx(styles.state, className)}
      data-size={size}
      data-tone={tone}
      aria-busy={loading || undefined}
    >
      {loading ? (
        <span className={styles.iconWrap} aria-hidden="true">
          <span className={styles.spinner} />
        </span>
      ) : icon !== undefined ? (
        <span className={styles.iconWrap} aria-hidden="true">
          {icon}
        </span>
      ) : null}
      <strong className={styles.title}>{title}</strong>
      {description !== undefined && description !== null && description !== '' ? (
        <p className={styles.description}>{description}</p>
      ) : null}
      {actions ? <div className={styles.actions}>{actions}</div> : null}
      {children ? <div className={styles.extra}>{children}</div> : null}
    </div>
  )
}
