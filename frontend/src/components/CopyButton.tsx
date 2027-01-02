import { useEffect, useRef, useState } from 'react'
import { Check, Copy } from 'lucide-react'
import { Button, useToast, type ButtonSize } from '@/ui'
import { copyText } from '@/utils/clipboard'

interface CopyButtonProps {
  value: string
  label?: string
  size?: ButtonSize
  className?: string
}

export function CopyButton({ value, label = '复制', size = 'xs', className }: CopyButtonProps) {
  const { showToast } = useToast()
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
    if (!ok) {
      showToast('error', '复制失败：无法写入剪贴板')
      return
    }
    setCopied(true)
    if (timerRef.current !== null) window.clearTimeout(timerRef.current)
    timerRef.current = window.setTimeout(() => setCopied(false), 1600)
  }

  return (
    <Button
      type="button"
      variant="secondary"
      size={size}
      className={className}
      onClick={() => void handleCopy()}
      aria-label={copied ? '已复制' : `${label} ${value}`}
    >
      {copied ? (
        <Check size={14} strokeWidth={2} aria-hidden="true" />
      ) : (
        <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
      )}
      <span>{copied ? '已复制' : label}</span>
    </Button>
  )
}
