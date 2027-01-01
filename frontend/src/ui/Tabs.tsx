import type { ReactNode } from 'react'
import styles from './Tabs.module.css'

export interface TabOption<T extends string | number> {
  value: T
  label: ReactNode
  disabled?: boolean
}

interface TabsProps<T extends string | number> {
  options: readonly TabOption<T>[]
  value: T
  onChange: (value: T) => void
  label: string
  variant?: 'segmented' | 'tabs'
  disabled?: boolean
  className?: string
}

/**
 * Shared tab / segmented-control implementation used across AgentX.
 * Control height is exactly --ax-component-size-small (32px), matching Select/Input/Button sm.
 */
export function Tabs<T extends string | number>({
  options,
  value,
  onChange,
  label,
  variant = 'segmented',
  disabled = false,
  className,
}: TabsProps<T>) {
  const isTabs = variant === 'tabs'
  return (
    <div
      className={className ? `${styles.tabs} ${className}` : styles.tabs}
      role={isTabs ? 'tablist' : 'group'}
      aria-label={label}
    >
      {options.map((option) => {
        const active = option.value === value
        const optionDisabled = disabled || option.disabled
        return (
          <button
            key={String(option.value)}
            type="button"
            role={isTabs ? 'tab' : undefined}
            aria-selected={isTabs ? active : undefined}
            aria-pressed={isTabs ? undefined : active}
            aria-current={isTabs && active ? 'true' : undefined}
            data-active={active ? 'true' : undefined}
            className={active ? `${styles.tab} ${styles.active}` : styles.tab}
            disabled={optionDisabled}
            onClick={() => {
              if (!active && !optionDisabled) onChange(option.value)
            }}
          >
            {option.label}
          </button>
        )
      })}
    </div>
  )
}
