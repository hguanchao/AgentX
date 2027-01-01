import type { ReactNode } from 'react'
import styles from '../views/SettingsView.module.css'

export interface SegmentedOption<T extends string | number> {
  value: T
  label: string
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
    <div className={styles.segmented} role="group" aria-label={label}>
      {options.map((option) => {
        const active = option.value === value
        return (
          <button
            key={String(option.value)}
            type="button"
            className={active ? `${styles.segBtn} ${styles.segActive}` : styles.segBtn}
            aria-pressed={active}
            disabled={disabled}
            onClick={() => {
              if (!active) onChange(option.value)
            }}
          >
            {option.label}
          </button>
        )
      })}
    </div>
  )
}

/** Titled settings card wrapper. */
export function Section({
  id,
  title,
  hint,
  badge,
  children,
}: {
  id: string
  title: string
  hint: string
  badge?: string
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
        <p className={styles.sectionHint}>{hint}</p>
      </div>
      <div className={styles.card}>{children}</div>
    </section>
  )
}
