import styles from './Toggle.module.css'

interface ToggleProps {
  checked: boolean
  onChange: () => void
  label: string
  disabled?: boolean
}

export function Toggle({ checked, onChange, label, disabled = false }: ToggleProps) {
  const className = checked ? `${styles.toggle} ${styles.on}` : styles.toggle

  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={className}
      disabled={disabled}
      onClick={onChange}
    />
  )
}
