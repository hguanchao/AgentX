import type { ReactNode } from 'react'
import { Select, Tabs } from '@/ui'
import styles from '../views/SettingsView.module.css'

export interface SegmentedOption<T extends string | number> {
  value: T
  label: string
}

export interface SettingsSelectOption {
  value: string
  label: string
  disabled?: boolean
}

export interface SettingsSelectGroup {
  label?: string
  options: SettingsSelectOption[]
}

/**
 * Settings-page facade over the shared Select primitive.
 * Keeps the historical API (size: default/compact/full) while delegating every
 * visual and interaction detail to @/ui.
 */
export function SettingsSelect({
  value,
  onChange,
  groups,
  label,
  placeholder,
  size = 'default',
  disabled = false,
}: {
  value: string
  onChange: (value: string) => void
  groups: SettingsSelectGroup[]
  label: string
  placeholder?: string
  size?: 'default' | 'compact' | 'full'
  disabled?: boolean
}) {
  return (
    <Select
      value={value}
      onChange={onChange}
      groups={groups}
      label={label}
      placeholder={placeholder}
      size="sm"
      width={size === 'compact' ? 'compact' : size === 'full' ? 'full' : 'auto'}
      disabled={disabled}
    />
  )
}

/** Segmented single-choice control used across the settings page. */
export function Segmented<T extends string | number>({
  value,
  options,
  onChange,
  label,
  disabled = false,
}: {
  value: T
  options: Array<SegmentedOption<T>>
  onChange: (value: T) => void
  label: string
  disabled?: boolean
}) {
  return (
    <Tabs
      value={value}
      options={options}
      onChange={onChange}
      label={label}
      disabled={disabled}
    />
  )
}

/** Titled settings card wrapper. */
export function Section({
  id,
  title,
  hint,
  badge,
  action,
  children,
}: {
  id: string
  title: string
  hint: string
  badge?: string
  action?: ReactNode
  children: ReactNode
}) {
  return (
    <section id={`settings-${id}`} className={styles.section} aria-labelledby={`settings-${id}-title`}>
      <div className={styles.sectionHead}>
        <div className={styles.sectionTitleRow}>
          <h2 id={`settings-${id}-title`} className={styles.sectionTitle}>
            {title}
          </h2>
          {badge ? <span className={styles.sectionBadge}>{badge}</span> : null}
        </div>
        <div className={styles.sectionHeadRight}>
          <p className={styles.sectionHint}>{hint}</p>
          {action ?? null}
        </div>
      </div>
      <div className={styles.card}>{children}</div>
    </section>
  )
}
