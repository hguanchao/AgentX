import {
  forwardRef,
  type InputHTMLAttributes,
  type ReactNode,
  type TextareaHTMLAttributes,
} from 'react'
import { cx } from './cx'
import styles from './Input.module.css'

export type InputSize = 'sm' | 'md'

export interface InputProps extends Omit<InputHTMLAttributes<HTMLInputElement>, 'size' | 'prefix'> {
  /** sm = 32px (settings forms), md = 36px (dialog / page forms). */
  size?: InputSize
  mono?: boolean
  invalid?: boolean
  /** Borderless mode for inputs embedded in a composite control that owns the shell. */
  bare?: boolean
  /** Leading slot (e.g. search icon); when present the input renders inside a shared shell. */
  prefix?: ReactNode
  /** Trailing slot (e.g. clear action). */
  suffix?: ReactNode
  /** Layout-only class for the shell (width / flex). */
  wrapperClassName?: string
  className?: string
}

/** Unified single-line text input. Layout-only classes (width/flex) may be passed via className. */
export const Input = forwardRef<HTMLInputElement, InputProps>(function Input(
  {
    size = 'md',
    mono = false,
    invalid = false,
    bare = false,
    className,
    wrapperClassName,
    prefix,
    suffix,
    type = 'text',
    ...rest
  },
  ref,
) {
  const control = (
    <input
      ref={ref}
      {...rest}
      type={type}
      className={cx(styles.control, className)}
      data-size={size}
      data-mono={mono ? 'true' : undefined}
      data-invalid={invalid ? 'true' : undefined}
      data-bare={bare ? 'true' : undefined}
      aria-invalid={invalid || undefined}
    />
  )

  if (prefix === undefined && suffix === undefined && wrapperClassName === undefined) {
    return control
  }

  return (
    <span
      className={cx(styles.wrap, wrapperClassName)}
      data-size={size}
      data-invalid={invalid ? 'true' : undefined}
    >
      {prefix !== undefined ? <span className={styles.affix}>{prefix}</span> : null}
      {control}
      {suffix !== undefined ? <span className={styles.affix}>{suffix}</span> : null}
    </span>
  )
})

export interface TextareaProps extends TextareaHTMLAttributes<HTMLTextAreaElement> {
  mono?: boolean
  invalid?: boolean
  className?: string
}

/** Unified multi-line text input. Layout-only classes (width/min-height) may be passed via className. */
export const Textarea = forwardRef<HTMLTextAreaElement, TextareaProps>(function Textarea(
  { mono = false, invalid = false, className, ...rest },
  ref,
) {
  return (
    <textarea
      ref={ref}
      {...rest}
      className={cx(styles.textarea, className)}
      data-mono={mono ? 'true' : undefined}
      data-invalid={invalid ? 'true' : undefined}
      aria-invalid={invalid || undefined}
    />
  )
})
