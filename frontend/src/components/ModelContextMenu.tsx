import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Copy, Play, SlidersHorizontal } from 'lucide-react'
import styles from './ModelContextMenu.module.css'

interface ModelContextMenuProps {
  x: number
  y: number
  modelId: string
  testing: boolean
  canTest: boolean
  onTest: () => void
  onCopy: () => void
  onSettings: () => void
  onClose: () => void
}

/** Right-click menu for a model row: test, copy ID, open advanced settings. */
export function ModelContextMenu({
  x,
  y,
  modelId,
  testing,
  canTest,
  onTest,
  onCopy,
  onSettings,
  onClose,
}: ModelContextMenuProps) {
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
  }, [x, y, modelId])

  useEffect(() => {
    menuRef.current?.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')?.focus({
      preventScroll: true,
    })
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
      className={styles.contextMenu}
      role="menu"
      aria-label={`模型 ${modelId} 操作`}
      style={{ left: pos.left, top: pos.top }}
      onContextMenu={(event) => event.preventDefault()}
    >
      <button
        type="button"
        className={styles.ctxItem}
        role="menuitem"
        disabled={testing || !canTest}
        onClick={onTest}
      >
        <Play size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>{testing ? '测试中…' : '测试此模型'}</span>
      </button>
      <button type="button" className={styles.ctxItem} role="menuitem" onClick={onCopy}>
        <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>复制模型 ID</span>
      </button>
      <div className={styles.ctxSep} role="separator" />
      <button type="button" className={styles.ctxItem} role="menuitem" onClick={onSettings}>
        <SlidersHorizontal size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>模型高级设置</span>
      </button>
    </div>
  )
}
