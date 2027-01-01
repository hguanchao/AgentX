import type { ReactNode } from 'react'
import * as Select from '@radix-ui/react-select'
import { Check, ChevronDown } from 'lucide-react'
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

/** Custom select used across settings, matching the AgentX popover styling. */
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
  const triggerClass =
    size === 'compact'
      ? `${styles.selectTrigger} ${styles.selectTriggerCompact}`
      : size === 'full'
        ? `${styles.selectTrigger} ${styles.selectTriggerFull}`
        : styles.selectTrigger
  const selectedLabel = groups
    .flatMap((group) => group.options)
    .find((option) => option.value === value)?.label
  return (
    <Select.Root value={value} onValueChange={onChange} disabled={disabled}>
      <Select.Trigger className={triggerClass} aria-label={label} title={selectedLabel}>
        <Select.Value placeholder={placeholder} />
        <Select.Icon className={styles.selectIcon}>
          <ChevronDown size={15} strokeWidth={1.8} aria-hidden="true" />
        </Select.Icon>
      </Select.Trigger>
      <Select.Portal>
        <Select.Content
          className={styles.selectContent}
          position="popper"
          sideOffset={6}
          collisionPadding={12}
        >
          <Select.Viewport className={styles.selectViewport}>
            {groups.map((group, index) => (
              <Select.Group key={`${group.label ?? 'group'}-${index}`}>
                {group.label ? (
                  <Select.Label className={styles.selectGroupLabel}>{group.label}</Select.Label>
                ) : null}
                {group.options.map((option) => (
                  <Select.Item
                    key={option.value}
                    value={option.value}
                    disabled={option.disabled}
                    className={styles.selectItem}
                  >
                    <Select.ItemText className={styles.selectItemText}>
                      {option.label}
                    </Select.ItemText>
                    <Select.ItemIndicator className={styles.selectIndicator}>
                      <Check size={13} strokeWidth={2.2} aria-hidden="true" />
                    </Select.ItemIndicator>
                  </Select.Item>
                ))}
              </Select.Group>
            ))}
          </Select.Viewport>
        </Select.Content>
      </Select.Portal>
    </Select.Root>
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
