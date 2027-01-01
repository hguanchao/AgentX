import styles from './Switch.module.css'

export interface SwitchProps {
  checked: boolean
  onChange: () => void
  label: string
  disabled?: boolean
}

/** The single switch primitive used by every settings form and card. */
export function Switch({ checked, onChange, label, disabled = false }: SwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={checked ? `${styles.toggle} ${styles.on}` : styles.toggle}
      disabled={disabled}
      onClick={onChange}
    />
  )
}
