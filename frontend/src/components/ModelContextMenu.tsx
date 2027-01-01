import { Copy, Play, SlidersHorizontal } from 'lucide-react'
import { ContextMenu, MenuItem, MenuSeparator } from '@/ui'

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
  return (
    <ContextMenu x={x} y={y} ariaLabel={`模型 ${modelId} 操作`} onClose={onClose}>
      <MenuItem disabled={testing || !canTest} onClick={onTest}>
        <Play size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>{testing ? '测试中…' : '测试此模型'}</span>
      </MenuItem>
      <MenuItem onClick={onCopy}>
        <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>复制模型 ID</span>
      </MenuItem>
      <MenuSeparator />
      <MenuItem onClick={onSettings}>
        <SlidersHorizontal size={14} strokeWidth={1.8} aria-hidden="true" />
        <span>模型高级设置</span>
      </MenuItem>
    </ContextMenu>
  )
}
