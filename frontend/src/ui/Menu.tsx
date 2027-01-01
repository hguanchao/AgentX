import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type ReactNode,
} from 'react'
import { cx } from './cx'
import styles from './Menu.module.css'

export interface ContextMenuProps {
  x: number
  y: number
  ariaLabel: string
  children: ReactNode
  onClose: () => void
}

/** Viewport-aware right-click menu shell shared by every context menu. */
export function ContextMenu({ x, y, ariaLabel, children, onClose }: ContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ left: x, top: y })

  useLayoutEffect(() => {
    const menu = menuRef.current
    if (!menu) return
    const rect = menu.getBoundingClientRect()
    const pad = 8
    setPos({
      left: Math.round(Math.min(Math.max(pad, x), window.innerWidth - rect.width - pad)),
      top: Math.round(Math.min(Math.max(pad, y), window.innerHeight - rect.height - pad)),
    })
  }, [x, y])

  useEffect(() => {
    menuRef.current
      ?.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')
      ?.focus({ preventScroll: true })
    const onPointerDown = (event: PointerEvent) => {
      if (!menuRef.current?.contains(event.target as Node | null)) onClose()
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      onClose()
    }
    const onScroll = () => onClose()
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('resize', onScroll)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('resize', onScroll)
    }
  }, [onClose])

  return (
    <div
      ref={menuRef}
      className={styles.menu}
      role="menu"
      aria-label={ariaLabel}
      style={{ left: pos.left, top: pos.top }}
      onContextMenu={(event) => event.preventDefault()}
    >
      {children}
    </div>
  )
}

export function MenuItem({
  className,
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button {...rest} type="button" role="menuitem" className={cx(styles.item, className)}>
      {children}
    </button>
  )
}

export function MenuSeparator() {
  return <div className={styles.separator} role="separator" />
}
