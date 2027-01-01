import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react'
import { createPortal } from 'react-dom'
import { Check, ChevronDown, LoaderCircle } from 'lucide-react'
import { PopoverPanel } from './Popover'
import { cx } from './cx'
import selectStyles from './Select.module.css'
import styles from './MultiSelect.module.css'

export interface MultiSelectOption {
  value: string
  label: string
  disabled?: boolean
}

export interface MultiSelectProps {
  values: string[]
  onChange: (values: string[]) => void
  /** Accessible name of the trigger and option list. */
  label: string
  options: MultiSelectOption[]
  placeholder?: string
  /** sm = 32px (settings default), md = 36px (form controls). */
  size?: 'sm' | 'md'
  /** auto = 280px, compact = 160px, full = 100% of container. */
  width?: 'auto' | 'compact' | 'full'
  disabled?: boolean
  loading?: boolean
  emptyText?: string
  className?: string
}

interface PopoverPosition {
  left: number
  top?: number
  bottom?: number
  width: number
  maxHeight: number
}

/**
 * Unified multi-select dropdown. Shares the Select trigger language and uses
 * a checkbox-style indicator for each option; the list stays open while toggling.
 */
export function MultiSelect({
  values,
  onChange,
  label,
  options,
  placeholder = '请选择',
  size = 'sm',
  width = 'auto',
  disabled = false,
  loading = false,
  emptyText = '暂无可选项',
  className,
}: MultiSelectProps) {
  const [open, setOpen] = useState(false)
  const [position, setPosition] = useState<PopoverPosition | null>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const popoverRef = useRef<HTMLDivElement>(null)

  const updatePosition = useCallback(() => {
    const trigger = triggerRef.current
    if (!trigger) return
    const rect = trigger.getBoundingClientRect()
    const margin = 12
    const gap = 6
    const maxWidth = Math.max(200, window.innerWidth - margin * 2)
    const panelWidth = Math.min(Math.max(rect.width, 260), maxWidth)
    const left = Math.min(
      Math.max(margin, rect.left),
      Math.max(margin, window.innerWidth - margin - panelWidth),
    )
    const spaceBelow = window.innerHeight - rect.bottom - gap - margin
    const spaceAbove = rect.top - gap - margin
    const placeAbove = spaceBelow < 200 && spaceAbove > spaceBelow
    const available = placeAbove ? spaceAbove : spaceBelow
    setPosition({
      left,
      top: placeAbove ? undefined : rect.bottom + gap,
      bottom: placeAbove ? window.innerHeight - rect.top + gap : undefined,
      width: panelWidth,
      maxHeight: Math.min(320, Math.max(140, available)),
    })
  }, [])

  useLayoutEffect(() => {
    if (!open) return
    updatePosition()
  }, [open, updatePosition])

  useEffect(() => {
    if (!open) return
    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null
      if (!target) return
      if (triggerRef.current?.contains(target) || popoverRef.current?.contains(target)) return
      setOpen(false)
    }
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setOpen(false)
        triggerRef.current?.focus()
      }
    }
    const handleReposition = () => updatePosition()
    document.addEventListener('pointerdown', handlePointerDown, true)
    document.addEventListener('keydown', handleKeyDown)
    window.addEventListener('resize', handleReposition)
    window.addEventListener('scroll', handleReposition, true)
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown, true)
      document.removeEventListener('keydown', handleKeyDown)
      window.removeEventListener('resize', handleReposition)
      window.removeEventListener('scroll', handleReposition, true)
    }
  }, [open, updatePosition])

  useEffect(() => {
    if (disabled && open) setOpen(false)
  }, [disabled, open])

  const selectedLabels = values.map(
    (value) => options.find((option) => option.value === value)?.label ?? value,
  )
  const summary =
    selectedLabels.length === 0
      ? ''
      : selectedLabels.length === 1
        ? selectedLabels[0]!
        : `${selectedLabels[0]} 等 ${selectedLabels.length} 个`

  const toggleOption = (option: MultiSelectOption) => {
    if (option.disabled) return
    const selected = values.includes(option.value)
    const nextValues = options
      .filter((item) =>
        item.value === option.value ? !selected : values.includes(item.value),
      )
      .map((item) => item.value)
    for (const value of values) {
      if (!options.some((item) => item.value === value)) nextValues.push(value)
    }
    onChange(nextValues)
  }

  const focusOption = (index: 'first' | 'last' | number) => {
    const items = Array.from(
      popoverRef.current?.querySelectorAll<HTMLButtonElement>(
        '[role="option"]:not(:disabled)',
      ) ?? [],
    )
    if (items.length === 0) return
    if (index === 'first') {
      items[0]?.focus()
      return
    }
    if (index === 'last') {
      items[items.length - 1]?.focus()
      return
    }
    const activeIndex = items.indexOf(document.activeElement as HTMLButtonElement)
    const nextIndex =
      activeIndex < 0
        ? index > 0
          ? 0
          : items.length - 1
        : (activeIndex + index + items.length) % items.length
    items[nextIndex]?.focus()
  }

  const handlePanelKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      focusOption(1)
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      focusOption(-1)
    } else if (event.key === 'Home') {
      event.preventDefault()
      focusOption('first')
    } else if (event.key === 'End') {
      event.preventDefault()
      focusOption('last')
    }
  }

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={cx(selectStyles.trigger, className)}
        data-size={size}
        data-width={width}
        data-state={open ? 'open' : 'closed'}
        data-placeholder={selectedLabels.length === 0 ? '' : undefined}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        title={selectedLabels.length > 0 ? selectedLabels.join('、') : placeholder}
        disabled={disabled}
        onClick={() => {
          if (open) {
            setOpen(false)
          } else {
            updatePosition()
            setOpen(true)
          }
        }}
        onKeyDown={(event) => {
          if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && !open) {
            event.preventDefault()
            updatePosition()
            setOpen(true)
            window.requestAnimationFrame(() => focusOption(1))
          }
        }}
      >
        <span className={selectStyles.value}>{summary || placeholder}</span>
        <span className={selectStyles.icon}>
          {loading ? (
            <LoaderCircle size={15} className={selectStyles.spin} aria-hidden="true" />
          ) : (
            <ChevronDown size={15} strokeWidth={1.8} aria-hidden="true" />
          )}
        </span>
      </button>
      {open && position
        ? createPortal(
            <PopoverPanel
              ref={popoverRef}
              className={styles.panel}
              style={{
                left: position.left,
                top: position.top,
                bottom: position.bottom,
                width: position.width,
                maxHeight: position.maxHeight,
              }}
              role="listbox"
              aria-label={`${label}多选`}
              aria-multiselectable="true"
              onKeyDown={handlePanelKeyDown}
            >
              <div className={styles.viewport}>
                {options.length === 0 ? (
                  <div className={styles.empty}>{emptyText}</div>
                ) : (
                  options.map((option) => {
                    const selected = values.includes(option.value)
                    return (
                      <button
                        key={option.value}
                        type="button"
                        role="option"
                        aria-selected={selected}
                        disabled={option.disabled}
                        className={cx(styles.item, selected && styles.itemSelected)}
                        onClick={() => toggleOption(option)}
                      >
                        <span className={styles.itemText}>{option.label}</span>
                        <span className={styles.checkBox} aria-hidden="true">
                          {selected ? <Check size={11} strokeWidth={3} /> : null}
                        </span>
                      </button>
                    )
                  })
                )}
              </div>
            </PopoverPanel>,
            document.body,
          )
        : null}
    </>
  )
}
