import { useEffect, useRef, useState } from 'react'
import { Check, Copy } from 'lucide-react'
import { copyText } from '@/utils/clipboard'
import styles from './CopyButton.module.css'

interface CopyButtonProps {
  value: string
  label?: string
  className?: string
}

export function CopyButton({ value, label = '复制', className }: CopyButtonProps) {
  const [copied, setCopied] = useState(false)
  const timerRef = useRef<number | null>(null)

  useEffect(
    () => () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current)
    },
    [],
  )

  const handleCopy = async () => {
    const ok = await copyText(value)
    if (!ok) return
    setCopied(true)
    if (timerRef.current !== null) window.clearTimeout(timerRef.current)
    timerRef.current = window.setTimeout(() => setCopied(false), 1600)
  }

  const classes = className ? `${styles.button} ${className}` : styles.button

  return (
    <button
      type="button"
      className={classes}
      onClick={() => void handleCopy()}
      aria-label={copied ? '已复制' : `${label} ${value}`}
    >
      {copied ? (
        <Check size={14} strokeWidth={2} aria-hidden="true" />
      ) : (
        <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
      )}
      <span>{copied ? '已复制' : label}</span>
    </button>
  )
}
