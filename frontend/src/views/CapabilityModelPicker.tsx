import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Check, ChevronDown, Search } from 'lucide-react'
import type { CapabilityModelOption, CapabilityTarget } from '@/api/client'
import { Input, PopoverPanel } from '@/ui'
import { lookupModelsDev } from '@/utils/modelsDev'
import styles from './CapabilityModelPicker.module.css'

export type CapabilityModelKind =
  | 'vision'
  | 'image_generation'
  | 'video_generation'
  | 'speech_to_text'
  | 'text_to_speech'

interface CapabilityModelPickerProps {
  label: string
  capability: CapabilityModelKind
  capabilityLabel: string
  value: CapabilityTarget
  options: CapabilityModelOption[]
  offNote: string
  onChange: (value: CapabilityTarget) => void
}

interface PickerRow {
  key: string
  target: CapabilityTarget
  title: string
  note?: string
  accent?: string
  groupKey?: string
  groupLabel?: string
  searchText: string
  reset?: boolean
}

function shortModelId(model: string): string {
  const trimmed = model.trim().toLowerCase()
  const slash = trimmed.lastIndexOf('/')
  return slash >= 0 ? trimmed.slice(slash + 1) : trimmed
}

function hasWord(id: string, word: string): boolean {
  return id.split(/[^a-z0-9]+/).some((part) => part === word)
}

function fallbackCapabilityMatch(model: string, capability: CapabilityModelKind): boolean {
  const id = shortModelId(model)
  if (capability === 'vision') return false
  if (capability === 'image_generation') {
    if (hasWord(id, 'video') || hasWord(id, 't2v') || hasWord(id, 'i2v')) return false
    return [
      'image',
      'imagen',
      'imagine',
      'dall-e',
      'dalle',
      'flux',
      'seedream',
      'cogview',
      'stable-diffusion',
      'sdxl',
      'wanx',
      'kolors',
      'hidream',
      'banana',
      'sensenova-u1',
      'midjourney',
    ].some((marker) => id.includes(marker))
  }
  if (capability === 'video_generation') {
    return (
      hasWord(id, 'video') ||
      hasWord(id, 't2v') ||
      hasWord(id, 'i2v') ||
      ['sora', 'veo', 'kling', 'seedance', 'cogvideo', 'hailuo', 'runway', 'pika', 'vidu'].some(
        (marker) => id.includes(marker),
      )
    )
  }
  if (capability === 'speech_to_text') {
    if (id.startsWith('gpt-live-') || id.startsWith('gpt-realtime-')) return false
    return ['whisper', 'transcribe', 'transcription', 'asr', 'sensevoice'].some((marker) =>
      id.includes(marker),
    )
  }
  return (
    id.startsWith('tts-') ||
    id.includes('-tts') ||
    id.includes('text-to-speech') ||
    id.includes('cosyvoice')
  )
}

export function modelSupportsCapability(
  option: CapabilityModelOption,
  capability: CapabilityModelKind,
): boolean {
  const meta = lookupModelsDev(option.model)
  if (capability === 'vision') {
    const inputs = option.inputTypes.length > 0 ? option.inputTypes : (meta?.inputTypes ?? [])
    return inputs.some((value) => value.toLowerCase() === 'image')
  }
  if (option.capabilities.some((value) => value === capability)) return true
  if (meta?.capabilities?.some((value) => value === capability)) return true
  if (capability === 'image_generation' && meta?.kind === 'image') return true
  if (capability === 'video_generation' && meta?.kind === 'video') return true
  return fallbackCapabilityMatch(option.model, capability)
}

function modelDisplayName(option: CapabilityModelOption): string {
  return lookupModelsDev(option.model)?.name?.trim() || option.model
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(Math.max(value, min), max)
}

/**
 * Searchable capability-scoped model picker, following Magpie's model picker:
 * Automatic/Off carry a note, only models with the requested capability are
 * listed, grouped by provider and filterable by model name or id.
 */
export function CapabilityModelPicker({
  label,
  capability,
  capabilityLabel,
  value,
  options,
  offNote,
  onChange,
}: CapabilityModelPickerProps) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [activeKey, setActiveKey] = useState('')
  const [position, setPosition] = useState<{
    left: number
    top?: number
    bottom?: number
    width: number
    maxHeight: number
  } | null>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const popoverRef = useRef<HTMLDivElement>(null)
  const searchRef = useRef<HTMLInputElement>(null)
  const listRef = useRef<HTMLDivElement>(null)

  const eligible = useMemo(
    () => options.filter((option) => modelSupportsCapability(option, capability)),
    [options, capability],
  )
  const eligibleFlat = useMemo(
    () => eligible.map((option) => ({ option, name: modelDisplayName(option) })),
    [eligible],
  )
  const groups = useMemo(() => {
    const map = new Map<
      string,
      { providerId: string; providerName: string; accent: string; models: typeof eligibleFlat }
    >()
    for (const entry of eligibleFlat) {
      const { option } = entry
      const group = map.get(option.providerId) ?? {
        providerId: option.providerId,
        providerName: option.providerName,
        accent: option.accent || 'var(--ax-color-primary)',
        models: [],
      }
      group.models.push(entry)
      map.set(option.providerId, group)
    }
    return [...map.values()]
  }, [eligibleFlat])

  const selectedRaw = typeof value === 'object' ? value.model : ''
  const selected = eligibleFlat.find((entry) => entry.option.value === selectedRaw)?.option ?? null
  const auto = eligibleFlat[0] ?? null
  const missing = Boolean(selectedRaw) && !selected

  const triggerText =
    value === 'auto'
      ? auto
        ? `自动 · ${auto.name} · ${auto.option.providerName}`
        : '自动 · 无可用模型'
      : value === 'off'
        ? '关闭'
        : selected
          ? `${modelDisplayName(selected)} · ${selected.providerName}`
          : `已失效 · ${selectedRaw}`
  const triggerTitle =
    value === 'auto'
      ? auto
        ? `自动：${auto.name} · ${auto.option.providerName}（${auto.option.value}）`
        : '自动：暂无支持该能力的模型'
      : value === 'off'
        ? '关闭'
        : selected
          ? `${modelDisplayName(selected)} · ${selected.providerName}（${selected.value}）`
          : `已失效 · ${selectedRaw}`

  const rows = useMemo(() => {
    const resetRows: PickerRow[] = [
      {
        key: 'option:auto',
        target: 'auto',
        title: '自动',
        note: auto
          ? `当前自动选择 ${auto.name} · ${auto.option.providerName}`
          : `暂无可用于${capabilityLabel}的模型`,
        searchText: `自动 auto ${auto?.name ?? ''} ${auto?.option.providerName ?? ''}`.toLowerCase(),
        reset: true,
      },
      {
        key: 'option:off',
        target: 'off',
        title: '关闭',
        note: offNote,
        searchText: `关闭 off ${offNote}`.toLowerCase(),
        reset: true,
      },
    ]
    const modelRows: PickerRow[] = eligibleFlat.map(({ option, name }) => ({
      key: `model:${option.value}`,
      target: { model: option.value },
      title: name,
      note: name !== option.model ? option.model : option.providerName,
      accent: option.accent,
      groupKey: option.providerId,
      groupLabel: option.providerName,
      searchText: `${name} ${option.model} ${option.value} ${option.providerName}`.toLowerCase(),
    }))
    return { resetRows, modelRows }
  }, [auto, capabilityLabel, eligibleFlat, offNote])

  const normalizedQuery = query.trim().toLowerCase()
  const visibleResetRows = useMemo(
    () =>
      rows.resetRows.filter(
        (row) => !normalizedQuery || row.searchText.includes(normalizedQuery),
      ),
    [rows.resetRows, normalizedQuery],
  )
  const visibleModelRows = useMemo(
    () =>
      normalizedQuery
        ? rows.modelRows.filter((row) => row.searchText.includes(normalizedQuery))
        : rows.modelRows,
    [rows.modelRows, normalizedQuery],
  )
  const visibleGroups = useMemo(() => {
    if (normalizedQuery) return []
    return groups
      .map((group) => ({
        ...group,
        rows: rows.modelRows.filter((row) => row.groupKey === group.providerId),
      }))
      .filter((group) => group.rows.length > 0)
  }, [groups, rows.modelRows, normalizedQuery])
  const flatVisibleRows = useMemo(() => {
    if (normalizedQuery) return [...visibleResetRows, ...visibleModelRows]
    return [...visibleResetRows, ...visibleGroups.flatMap((group) => group.rows)]
  }, [normalizedQuery, visibleResetRows, visibleModelRows, visibleGroups])

  const close = useCallback(() => {
    setOpen(false)
    setPosition(null)
  }, [])

  const updatePosition = useCallback(() => {
    const trigger = triggerRef.current
    if (!trigger) return
    const rect = trigger.getBoundingClientRect()
    const margin = 8
    const width = Math.min(Math.max(rect.width, 360), window.innerWidth - margin * 2)
    const left = clamp(rect.right - width, margin, window.innerWidth - width - margin)
    const spaceBelow = window.innerHeight - rect.bottom - margin
    const spaceAbove = rect.top - margin
    const openUp = spaceBelow < 250 && spaceAbove > spaceBelow
    const maxHeight = Math.min(380, Math.max(180, openUp ? spaceAbove : spaceBelow))
    if (openUp) {
      setPosition({
        left,
        width,
        maxHeight,
        bottom: Math.max(margin, window.innerHeight - rect.top + 6),
      })
    } else {
      setPosition({
        left,
        width,
        maxHeight,
        top: Math.min(rect.bottom + 6, window.innerHeight - maxHeight - margin),
      })
    }
  }, [])

  useLayoutEffect(() => {
    if (!open) return
    updatePosition()
  }, [open, updatePosition])

  useEffect(() => {
    if (!open) return
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null
      if (popoverRef.current?.contains(target) || triggerRef.current?.contains(target)) return
      close()
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      close()
      triggerRef.current?.focus()
    }
    const onScroll = (event: Event) => {
      if (popoverRef.current?.contains(event.target as Node | null)) return
      close()
    }
    const onResize = () => close()
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('resize', onResize)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('resize', onResize)
    }
  }, [open, close])

  useEffect(() => {
    if (!open) return
    const frame = requestAnimationFrame(() => searchRef.current?.focus({ preventScroll: true }))
    return () => cancelAnimationFrame(frame)
  }, [open])

  useEffect(() => {
    if (!open) return
    if (!flatVisibleRows.some((row) => row.key === activeKey)) {
      const selectedKey = selectedRaw
        ? `model:${selectedRaw}`
        : value === 'off'
          ? 'option:off'
          : 'option:auto'
      const next =
        flatVisibleRows.find((row) => row.key === selectedKey)?.key ?? flatVisibleRows[0]?.key ?? ''
      setActiveKey(next)
    }
  }, [activeKey, flatVisibleRows, open, selectedRaw, value])

  useEffect(() => {
    if (!open) return
    listRef.current
      ?.querySelector<HTMLElement>('[data-active="true"]')
      ?.scrollIntoView({ block: 'nearest' })
  }, [activeKey, open])

  const openPicker = () => {
    setQuery('')
    setActiveKey('')
    setOpen(true)
  }

  const togglePicker = () => {
    if (open) close()
    else openPicker()
  }

  const commit = (row: PickerRow) => {
    onChange(row.target)
    close()
    triggerRef.current?.focus()
  }

  const moveActive = (delta: number) => {
    if (flatVisibleRows.length === 0) return
    const current = flatVisibleRows.findIndex((row) => row.key === activeKey)
    const next =
      current < 0
        ? delta > 0
          ? 0
          : flatVisibleRows.length - 1
        : (current + delta + flatVisibleRows.length) % flatVisibleRows.length
    setActiveKey(flatVisibleRows[next]?.key ?? '')
  }

  const renderRow = (row: PickerRow) => {
    const checked =
      (row.key === 'option:auto' && value === 'auto') ||
      (row.key === 'option:off' && value === 'off') ||
      (row.key === `model:${selectedRaw}` && Boolean(selectedRaw))
    const active = row.key === activeKey
    return (
      <button
        key={row.key}
        type="button"
        role="option"
        aria-selected={checked}
        data-active={active || undefined}
        data-selected={checked ? 'true' : undefined}
        className={
          active
            ? `${styles.item} ${styles.itemActive}`
            : row.reset
              ? `${styles.item} ${styles.itemReset}`
              : styles.item
        }
        onMouseMove={() => {
          if (!active) setActiveKey(row.key)
        }}
        onClick={() => commit(row)}
      >
        <span className={styles.itemTitle}>{row.title}</span>
        {row.note ? <span className={styles.itemNote}>{row.note}</span> : null}
        <span className={styles.itemCheck} aria-hidden="true">
          {checked ? <Check size={13} strokeWidth={2.2} /> : null}
        </span>
      </button>
    )
  }

  const noMatches = flatVisibleRows.length === 0

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={`${styles.trigger}${open ? ` ${styles.triggerOpen}` : ''}`}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={open}
        title={triggerTitle}
        onClick={togglePicker}
        onKeyDown={(event) => {
          if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault()
            if (!open) openPicker()
          }
        }}
      >
        <span
          className={`${styles.triggerLabel}${missing ? ` ${styles.triggerMissing}` : ''}`}
        >
          {triggerText}
        </span>
        <ChevronDown
          size={15}
          strokeWidth={1.8}
          aria-hidden="true"
          className={`${styles.chevron}${open ? ` ${styles.chevronOpen}` : ''}`}
        />
      </button>
      {open && position
        ? createPortal(
            <PopoverPanel
              ref={popoverRef}
              style={{
                left: position.left,
                top: position.top,
                bottom: position.bottom,
                width: position.width,
                maxHeight: position.maxHeight,
              }}
              role="dialog"
              aria-label={`${label}选择`}
              onKeyDown={(event) => {
                if (event.key === 'ArrowDown') {
                  event.preventDefault()
                  moveActive(1)
                } else if (event.key === 'ArrowUp') {
                  event.preventDefault()
                  moveActive(-1)
                } else if (event.key === 'Enter') {
                  const row = flatVisibleRows.find((item) => item.key === activeKey)
                  if (row) {
                    event.preventDefault()
                    commit(row)
                  }
                } else if (event.key === 'Home') {
                  event.preventDefault()
                  setActiveKey(flatVisibleRows[0]?.key ?? '')
                } else if (event.key === 'End') {
                  event.preventDefault()
                  setActiveKey(flatVisibleRows[flatVisibleRows.length - 1]?.key ?? '')
                }
              }}
            >
              <div className={styles.searchBox}>
                <Input
                  ref={searchRef}
                  size="sm"
                  prefix={<Search size={14} strokeWidth={1.8} aria-hidden="true" />}
                  value={query}
                  placeholder="筛选模型名称或 ID…"
                  aria-label={`筛选${label}`}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(event) => setQuery(event.target.value)}
                />
              </div>
              <div ref={listRef} className={styles.list} role="listbox" aria-label={label}>
                {normalizedQuery ? (
                  flatVisibleRows.length > 0 ? (
                    <>
                      <div className={styles.groupLabel}>筛选结果</div>
                      {flatVisibleRows.map(renderRow)}
                    </>
                  ) : null
                ) : (
                  <>
                    <div className={styles.resetGroup}>{visibleResetRows.map(renderRow)}</div>
                    {visibleGroups.length > 0 ? (
                      visibleGroups.map((group) => (
                        <div key={group.providerId} className={styles.group}>
                          <div className={styles.groupLabel}>
                            <span
                              className={styles.groupDot}
                              style={{ background: group.accent }}
                              aria-hidden="true"
                            />
                            <span className={styles.groupName}>{group.providerName}</span>
                          </div>
                          {group.rows.map(renderRow)}
                        </div>
                      ))
                    ) : (
                      <div className={styles.empty}>
                        <strong>没有支持{capabilityLabel}的模型</strong>
                        <span>
                          {capability === 'vision'
                            ? '请在供应商的模型高级设置中，将模型输入类型勾选「图片」，或确认模型已在 models.dev 中标记支持图片输入。'
                            : '请在供应商的模型高级设置中，为该模型勾选对应能力后保存；仅启用且支持该协议接口的自定义 API 供应商模型会列出。'}
                        </span>
                      </div>
                    )}
                  </>
                )}
                {noMatches ? (
                  <div className={styles.empty}>
                    <strong>没有匹配的模型</strong>
                    <span>尝试更换关键词，或清空筛选查看全部可用模型。</span>
                  </div>
                ) : null}
              </div>
            </PopoverPanel>,
            document.body,
          )
        : null}
    </>
  )
}
