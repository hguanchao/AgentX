import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Check, CircleX, Info, TriangleAlert, X } from 'lucide-react'
import styles from './Toast.module.css'

export type ToastTone = 'success' | 'info' | 'warn' | 'error'

function ToastIcon({ tone }: { tone: ToastTone }) {
  switch (tone) {
    case 'success':
      return <Check size={16} strokeWidth={2.4} />
    case 'info':
      return <Info size={16} strokeWidth={2} />
    case 'warn':
      return <TriangleAlert size={15} strokeWidth={1.9} />
    case 'error':
      return <CircleX size={16} strokeWidth={2} />
  }
}

interface ToastOptions {
  durationMs?: number
}

interface ToastEntryData {
  id: number
  tone: ToastTone
  message: string
  cycle: number
  durationMs: number
}

export interface ToastPreferences {
  durationMs: number
  stickyErrors: boolean
}

interface ToastContextValue {
  showToast: (tone: ToastTone, message: string, options?: ToastOptions) => void
  configure: (preferences: ToastPreferences) => void
}

const ToastContext = createContext<ToastContextValue | null>(null)

const DEFAULT_DURATION_MS = 4800
const DEFAULT_PREFERENCES: ToastPreferences = {
  durationMs: DEFAULT_DURATION_MS,
  stickyErrors: false,
}
/** Matches toast-slot-out / toast-slide-out durations in Toast.module.css. */
const EXIT_MS = 300

function ToastEntry({
  item,
  onRemove,
}: {
  item: ToastEntryData
  onRemove: (id: number) => void
}) {
  const [leaving, setLeaving] = useState(false)

  useEffect(() => {
    setLeaving(false)
    if (item.durationMs <= 0) return
    const timer = window.setTimeout(() => setLeaving(true), item.durationMs)
    return () => window.clearTimeout(timer)
  }, [item.cycle, item.durationMs])

  useEffect(() => {
    if (!leaving) return
    const timer = window.setTimeout(() => onRemove(item.id), EXIT_MS)
    return () => window.clearTimeout(timer)
  }, [leaving, item.id, onRemove])

  return (
    <div className={styles.slot} data-leaving={leaving ? 'true' : undefined}>
      <div className={styles.slotInner}>
        <div
          className={leaving ? `${styles.toast} ${styles.leaving}` : styles.toast}
          data-tone={item.tone}
          role={item.tone === 'error' ? 'alert' : 'status'}
        >
          <span className={styles.icon} aria-hidden="true">
            <ToastIcon tone={item.tone} />
          </span>
          <span className={styles.message}>{item.message}</span>
          <button
            type="button"
            className={styles.close}
            onClick={() => setLeaving(true)}
            aria-label="关闭提示"
          >
            <X size={13} strokeWidth={2} aria-hidden="true" />
          </button>
        </div>
      </div>
    </div>
  )
}

export function ToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<ToastEntryData[]>([])
  const nextIdRef = useRef(0)
  const preferencesRef = useRef<ToastPreferences>(DEFAULT_PREFERENCES)

  const configure = useCallback((preferences: ToastPreferences) => {
    preferencesRef.current = preferences
  }, [])

  const showToast = useCallback<
    (tone: ToastTone, message: string, options?: ToastOptions) => void
  >((tone, message, options) => {
    const text = message.trim()
    if (!text) return
    const preferences = preferencesRef.current
    const durationMs =
      options?.durationMs ??
      (tone === 'error' && preferences.stickyErrors ? 0 : preferences.durationMs)
    const nextId = ++nextIdRef.current
    setItems((prev) => {
      const existing = prev.find((item) => item.message === text)
      if (existing) {
        return prev.map((item) =>
          item.id === existing.id
            ? { ...item, tone, cycle: item.cycle + 1, durationMs }
            : item,
        )
      }
      return [...prev, { id: nextId, tone, message: text, cycle: 0, durationMs }]
    })
  }, [])

  const removeToast = useCallback((id: number) => {
    setItems((prev) => prev.filter((item) => item.id !== id))
  }, [])

  const value = useMemo(() => ({ showToast, configure }), [showToast, configure])

  return (
    <ToastContext.Provider value={value}>
      {children}
      {items.length > 0
        ? createPortal(
            <div className={styles.layer}>
              <div className={styles.stack}>
                {items.map((item) => (
                  <ToastEntry key={item.id} item={item} onRemove={removeToast} />
                ))}
              </div>
            </div>,
            document.body,
          )
        : null}
    </ToastContext.Provider>
  )
}

export function useToast(): ToastContextValue {
  const value = useContext(ToastContext)
  if (!value) throw new Error('useToast must be used within ToastProvider')
  return value
}
