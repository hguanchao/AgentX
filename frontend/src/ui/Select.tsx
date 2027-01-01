import * as SelectPrimitive from '@radix-ui/react-select'
import { Check, ChevronDown, LoaderCircle } from 'lucide-react'
import { cx } from './cx'
import styles from './Select.module.css'

export interface SelectOption {
  value: string
  label: string
  /** 选项次要说明（如 User-Agent）。在下拉选项中与名称左右同行展示，触发器仍只显示 label。 */
  description?: string
  disabled?: boolean
}

export interface SelectGroup {
  label?: string
  options: SelectOption[]
}

export interface SelectProps {
  value: string
  onChange: (value: string) => void
  /** Accessible name of the trigger. */
  label: string
  options?: SelectOption[]
  groups?: SelectGroup[]
  placeholder?: string
  /** sm = 32px (settings default), md = 36px (form controls). */
  size?: 'sm' | 'md'
  /** auto = 280px, compact = 160px, full = 100% of container. */
  width?: 'auto' | 'compact' | 'full'
  disabled?: boolean
  loading?: boolean
  className?: string
}

/**
 * Unified dropdown built on Radix Select. Every dropdown in the app renders through
 * this component so trigger, popup, highlight and checked states stay identical.
 */
export function Select({
  value,
  onChange,
  label,
  options,
  groups,
  placeholder,
  size = 'sm',
  width = 'auto',
  disabled = false,
  loading = false,
  className,
}: SelectProps) {
  const resolvedGroups: SelectGroup[] = groups ?? [{ options: options ?? [] }]
  const selectedLabel = resolvedGroups
    .flatMap((group) => group.options)
    .find((option) => option.value === value)?.label

  return (
    <SelectPrimitive.Root value={value} onValueChange={onChange} disabled={disabled}>
      <SelectPrimitive.Trigger
        className={cx(styles.trigger, className)}
        data-size={size}
        data-width={width}
        aria-label={label}
        title={selectedLabel}
      >
        <SelectPrimitive.Value className={styles.value} placeholder={placeholder}>
          {selectedLabel}
        </SelectPrimitive.Value>
        <SelectPrimitive.Icon className={styles.icon}>
          {loading ? (
            <LoaderCircle size={15} className={styles.spin} aria-hidden="true" />
          ) : (
            <ChevronDown size={15} strokeWidth={1.8} aria-hidden="true" />
          )}
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          className={styles.content}
          position="popper"
          sideOffset={6}
          collisionPadding={12}
        >
          <SelectPrimitive.Viewport className={styles.viewport}>
            {resolvedGroups.map((group, index) => (
              <SelectPrimitive.Group key={`${group.label ?? 'group'}-${index}`}>
                {group.label ? (
                  <SelectPrimitive.Label className={styles.groupLabel}>
                    {group.label}
                  </SelectPrimitive.Label>
                ) : null}
                {group.options.map((option) => (
                  <SelectPrimitive.Item
                    key={option.value}
                    value={option.value}
                    textValue={option.label}
                    disabled={option.disabled}
                    className={styles.item}
                  >
                    <span className={styles.itemText}>
                      <SelectPrimitive.ItemText>
                        <span className={styles.itemLabel}>{option.label}</span>
                      </SelectPrimitive.ItemText>
                      {option.description ? (
                        <span className={styles.itemDescription} title={option.description}>
                          {option.description}
                        </span>
                      ) : null}
                    </span>
                    <SelectPrimitive.ItemIndicator className={styles.indicator}>
                      <Check size={13} strokeWidth={2.2} aria-hidden="true" />
                    </SelectPrimitive.ItemIndicator>
                  </SelectPrimitive.Item>
                ))}
              </SelectPrimitive.Group>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  )
}
