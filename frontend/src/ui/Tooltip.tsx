import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from 'react'
import { createPortal } from 'react-dom'
import { CircleHelp } from 'lucide-react'
import styles from './Tooltip.module.css'

/** Hover/focus tooltip anchored to a question-mark trigger; pinned on click. */
export function Tooltip({ text, label }: { text: string; label: string }) {
  const [open, setOpen] = useState(false)
  const [pinned, setPinned] = useState(false)
  const [pos, setPos] = useState<{
    left: number
    top: number
    placement: 'top' | 'bottom'
    arrowX: number
  } | null>(null)
  const buttonRef = useRef<HTMLButtonElement>(null)
  const tipRef = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    if (!open) {
      setPos(null)
      return
    }
    const trigger = buttonRef.current
    const tip = tipRef.current
    if (!trigger || !tip) return
    const triggerRect = trigger.getBoundingClientRect()
    const tipRect = tip.getBoundingClientRect()
    const pad = 8
    const gap = 7
    let placement: 'top' | 'bottom' = 'top'
    let top = triggerRect.top - tipRect.height - gap
    if (top < pad) {
      placement = 'bottom'
      top = triggerRect.bottom + gap
    }
    if (top + tipRect.height > window.innerHeight - pad) {
      top = Math.max(pad, window.innerHeight - pad - tipRect.height)
    }
    let left = triggerRect.left + triggerRect.width / 2 - tipRect.width / 2
    left = Math.min(Math.max(pad, left), window.innerWidth - tipRect.width - pad)
    const arrowX = Math.min(
      Math.max(12, triggerRect.left + triggerRect.width / 2 - left),
      tipRect.width - 12,
    )
    setPos({
      left: Math.round(left),
      top: Math.round(top),
      placement,
      arrowX: Math.round(arrowX),
    })
  }, [open, text])

  useEffect(() => {
    if (!open) return
    const close = () => {
      setPinned(false)
      setOpen(false)
    }
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null
      if (buttonRef.current?.contains(target) || tipRef.current?.contains(target)) return
      close()
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      close()
    }
    const onScroll = () => close()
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
  }, [open])

  const hide = () => {
    if (!pinned) setOpen(false)
  }

  const tipStyle = {
    left: pos?.left ?? 0,
    top: pos?.top ?? 0,
    visibility: pos ? 'visible' : 'hidden',
    '--help-arrow-x': `${pos?.arrowX ?? 0}px`,
  } as CSSProperties

  return (
    <>
      <button
        ref={buttonRef}
        type="button"
        className={styles.helpBtn}
        data-open={open}
        aria-label={label}
        onMouseEnter={() => {
          if (!pinned) setOpen(true)
        }}
        onMouseLeave={hide}
        onFocus={() => {
          if (!pinned) setOpen(true)
        }}
        onBlur={hide}
        onClick={(event) => {
          event.preventDefault()
          event.stopPropagation()
          if (pinned) {
            setPinned(false)
            setOpen(false)
          } else {
            setPinned(true)
            setOpen(true)
          }
        }}
      >
        <CircleHelp size={13} strokeWidth={1.9} aria-hidden="true" />
      </button>
      {open
        ? createPortal(
            <div
              ref={tipRef}
              className={styles.helpTip}
              role="tooltip"
              data-placement={pos?.placement ?? 'top'}
              style={tipStyle}
            >
              {text}
            </div>,
            document.body,
          )
        : null}
    </>
  )
}
