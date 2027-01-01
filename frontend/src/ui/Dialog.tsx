import {
  createContext,
  useContext,
  type ComponentPropsWithoutRef,
  type CSSProperties,
  type ReactNode,
  type Ref,
} from 'react'
import * as DialogPrimitive from '@radix-ui/react-dialog'
import { X } from 'lucide-react'
import { Button } from './Button'
import { cx } from './cx'
import styles from './Dialog.module.css'

export type DialogSize = 'xs' | 'sm' | 'md' | 'lg' | 'xl'

type ContentProps = ComponentPropsWithoutRef<typeof DialogPrimitive.Content>

/** Tracks nesting so a dialog opened from inside another dialog stacks above it. */
const DialogDepthContext = createContext(0)

export interface DialogProps {
  open: boolean
  onOpenChange?: (open: boolean) => void
  /** Width preset; every dialog uses the same overlay, radius, shadow and motion. */
  size?: DialogSize
  /** Layout hook for the panel; chrome must never be redefined here. */
  className?: string
  contentRef?: Ref<HTMLDivElement>
  tabIndex?: number
  onOpenAutoFocus?: ContentProps['onOpenAutoFocus']
  onEscapeKeyDown?: ContentProps['onEscapeKeyDown']
  children: ReactNode
}

/**
 * Unified modal primitive (built on Radix Dialog).
 * Convention: feature code never imports @radix-ui/react-dialog directly and never
 * renders its own overlay / panel / close button.
 */
export function Dialog({
  open,
  onOpenChange,
  size = 'md',
  className,
  contentRef,
  tabIndex,
  onOpenAutoFocus,
  onEscapeKeyDown,
  children,
}: DialogProps) {
  const depth = useContext(DialogDepthContext)

  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay
          className={styles.overlay}
          data-nesting={depth > 0 ? depth : undefined}
        />
        <DialogPrimitive.Content
          ref={contentRef}
          className={cx(styles.content, className)}
          data-size={size}
          data-nesting={depth > 0 ? depth : undefined}
          tabIndex={tabIndex}
          aria-describedby={undefined}
          onOpenAutoFocus={onOpenAutoFocus}
          onEscapeKeyDown={onEscapeKeyDown}
        >
          <DialogDepthContext.Provider value={depth + 1}>{children}</DialogDepthContext.Provider>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  )
}

export interface DialogHeaderProps {
  title: ReactNode
  subtitle?: ReactNode
  subtitleClassName?: string
  leading?: ReactNode
  extra?: ReactNode
  closable?: boolean
  closeLabel?: string
}

export function DialogHeader({
  title,
  subtitle,
  subtitleClassName,
  leading,
  extra,
  closable = true,
  closeLabel = '关闭',
}: DialogHeaderProps) {
  const hasExtra = Boolean(extra) || closable

  return (
    <header className={styles.header}>
      <div className={styles.headerMain}>
        {leading}
        <div className={styles.heading}>
          <DialogPrimitive.Title className={styles.title}>{title}</DialogPrimitive.Title>
          {subtitle ? (
            <div className={cx(styles.subtitle, subtitleClassName)}>{subtitle}</div>
          ) : null}
        </div>
      </div>
      {hasExtra ? (
        <div className={styles.headerExtra}>
          {extra}
          {closable ? (
            <DialogPrimitive.Close asChild>
              <button type="button" className={styles.close} aria-label={closeLabel}>
                <X size={17} strokeWidth={1.8} aria-hidden="true" />
              </button>
            </DialogPrimitive.Close>
          ) : null}
        </div>
      ) : null}
    </header>
  )
}

export interface DialogIconProps {
  children: ReactNode
  size?: 'md' | 'sm'
  style?: CSSProperties
  className?: string
}

/** Standard leading badge for dialog headers (provider avatar, feature glyph, ...). */
export function DialogIcon({ children, size = 'md', style, className }: DialogIconProps) {
  return (
    <span className={cx(styles.icon, className)} data-size={size} style={style} aria-hidden="true">
      {children}
    </span>
  )
}

export interface DialogBodyProps {
  children: ReactNode
  className?: string
  id?: string
}

export function DialogBody({ children, className, id }: DialogBodyProps) {
  return (
    <div id={id} className={cx(styles.body, className)}>
      {children}
    </div>
  )
}

export interface DialogFooterProps {
  children: ReactNode
  className?: string
}

export function DialogFooter({ children, className }: DialogFooterProps) {
  return <footer className={cx(styles.footer, className)}>{children}</footer>
}

export interface ConfirmDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  description: ReactNode
  confirmLabel: string
  cancelLabel?: string
  tone?: 'danger' | 'primary'
  onConfirm: () => void
  onCancel?: () => void
}

/** Standard confirmation box (Element Plus MessageBox equivalent). */
export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  confirmLabel,
  cancelLabel = '取消',
  tone = 'danger',
  onConfirm,
  onCancel,
}: ConfirmDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange} size="xs" className={styles.confirmPanel}>
      <DialogPrimitive.Title className={styles.confirmTitle}>{title}</DialogPrimitive.Title>
      <DialogPrimitive.Description className={styles.confirmText}>
        {description}
      </DialogPrimitive.Description>
      <div className={styles.confirmActions}>
        <Button
          variant="secondary"
          size="sm"
          autoFocus
          onClick={() => {
            onOpenChange(false)
            onCancel?.()
          }}
        >
          {cancelLabel}
        </Button>
        <Button
          variant={tone === 'danger' ? 'danger' : 'primary'}
          size="sm"
          onClick={() => {
            onOpenChange(false)
            onConfirm()
          }}
        >
          {confirmLabel}
        </Button>
      </div>
    </Dialog>
  )
}
