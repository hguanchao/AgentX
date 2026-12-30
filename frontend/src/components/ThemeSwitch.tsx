import type { KeyboardEvent } from 'react'
import type { LucideIcon } from 'lucide-react'
import { Monitor, Moon, Sun } from 'lucide-react'
import type { ThemeMode } from '@/types'
import styles from './ThemeSwitch.module.css'

interface ThemeOption {
  value: ThemeMode
  label: string
  icon: LucideIcon
}

const OPTIONS: ThemeOption[] = [
  { value: 'system', label: '系统', icon: Monitor },
  { value: 'light', label: '浅色', icon: Sun },
  { value: 'dark', label: '深色', icon: Moon },
]

interface ThemeSwitchProps {
  value: ThemeMode
  onChange: (mode: ThemeMode) => void
}

export function ThemeSwitch({ value, onChange }: ThemeSwitchProps) {
  const activeIndex = Math.max(
    0,
    OPTIONS.findIndex((option) => option.value === value),
  )

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step =
      event.key === 'ArrowRight' || event.key === 'ArrowDown'
        ? 1
        : event.key === 'ArrowLeft' || event.key === 'ArrowUp'
          ? -1
          : 0
    if (step === 0) return

    event.preventDefault()
    const nextIndex = (activeIndex + step + OPTIONS.length) % OPTIONS.length
    const nextOption = OPTIONS[nextIndex]
    if (!nextOption) return
    onChange(nextOption.value)
    event.currentTarget.querySelectorAll<HTMLButtonElement>('button')[nextIndex]?.focus()
  }

  return (
    <div className={styles.segment} role="radiogroup" aria-label="主题" onKeyDown={handleKeyDown}>
      <span className={styles.thumb} data-index={activeIndex} aria-hidden="true" />
      {OPTIONS.map(({ value: optionValue, label, icon: Icon }) => {
        const checked = optionValue === value
        const className = checked ? `${styles.option} ${styles.active}` : styles.option

        return (
          <button
            key={optionValue}
            type="button"
            role="radio"
            aria-checked={checked}
            tabIndex={checked ? 0 : -1}
            className={className}
            onClick={() => onChange(optionValue)}
          >
            <Icon size={14} strokeWidth={1.8} aria-hidden="true" />
            <span>{label}</span>
          </button>
        )
      })}
    </div>
  )
}