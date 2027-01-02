import { useCallback, useEffect, useMemo, useState } from 'react'
import {
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  Fingerprint,
  Info,
  Play,
  Square,
  Trash2,
  X,
} from 'lucide-react'
import {
  cancelFingerprintRun,
  deleteFingerprintHistory,
  fetchFingerprintChallenges,
  fetchFingerprintHistory,
  fetchFingerprintRun,
  fetchRouteGroups,
  startFingerprintRun,
  type FingerprintChallenge,
  type FingerprintRun,
  type FingerprintSample,
  type FingerprintTarget,
  type PublicProvider,
  type RouteGroup,
} from '@/api/client'
import { Button, ConfirmDialog, MultiSelect, useToast } from '@/ui'
import { copyText } from '@/utils/clipboard'
import { errorText } from '@/utils/errors'
import { formatTime } from '@/utils/format'
import styles from './FingerprintView.module.css'

const MAX_MODELS = 12

const TARGET_STATUS_LABELS: Record<FingerprintTarget['status'], string> = {
  pending: '等待中',
  running: '请求中',
  done: '已完成',
  canceled: '已取消',
}

const RUN_STATUS_LABELS: Record<FingerprintRun['status'], string> = {
  running: '检测中',
  completed: '已完成',
  canceled: '已取消',
}

function sampleFor(target: FingerprintTarget, challengeId: string): FingerprintSample | undefined {
  return target.samples.find((sample) => sample.challengeId === challengeId)
}

interface PairScore {
  comparable: number
  matches: number
}

function compareTargets(
  left: FingerprintTarget,
  right: FingerprintTarget,
  challenges: FingerprintChallenge[],
): PairScore {
  let comparable = 0
  let matches = 0
  for (const challenge of challenges) {
    const a = sampleFor(left, challenge.id)
    const b = sampleFor(right, challenge.id)
    if (!a?.ok || !b?.ok) continue
    if (a.answer === undefined || b.answer === undefined) continue
    comparable += 1
    if (a.answer === b.answer) matches += 1
  }
  return { comparable, matches }
}

interface FingerprintViewProps {
  providers: PublicProvider[]
}

export function FingerprintView({ providers }: FingerprintViewProps) {
  const [challenges, setChallenges] = useState<FingerprintChallenge[]>([])
  const [routeGroups, setRouteGroups] = useState<RouteGroup[]>([])
  const [history, setHistory] = useState<FingerprintRun[]>([])
  const [selected, setSelected] = useState<string[]>([])
  const [run, setRun] = useState<FingerprintRun | null>(null)
  const [starting, setStarting] = useState(false)
  const [expanded, setExpanded] = useState<string | null>(null)
  const [deleting, setDeleting] = useState<FingerprintRun | null>(null)
  const { showToast } = useToast()

  const refreshHistory = useCallback(async () => {
    try {
      const list = await fetchFingerprintHistory()
      setHistory(list)
    } catch {
      // 历史加载失败不影响当前检测结果展示
    }
  }, [])

  useEffect(() => {
    let cancelled = false
    fetchFingerprintChallenges()
      .then((list) => {
        if (!cancelled) setChallenges(list)
      })
      .catch((err) => showToast('error', `读取挑战题目失败：${errorText(err)}`))
    fetchFingerprintHistory()
      .then((list) => {
        if (!cancelled) setHistory(list)
      })
      .catch(() => undefined)
    fetchRouteGroups()
      .then((list) => {
        if (!cancelled) setRouteGroups(list)
      })
      .catch(() => undefined)
    return () => {
      cancelled = true
    }
  }, [showToast])

  const runningId = run?.status === 'running' ? run.id : null
  useEffect(() => {
    if (!runningId) return
    let cancelled = false
    const timer = window.setInterval(() => {
      fetchFingerprintRun(runningId)
        .then((next) => {
          if (cancelled) return
          setRun(next)
          if (next.status !== 'running') void refreshHistory()
        })
        .catch(() => undefined)
    }, 800)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [runningId, refreshHistory])

  const modelOptions = useMemo(() => {
    const out: Array<{ value: string; label: string }> = []
    const seen = new Set<string>()
    const push = (value: string, label: string) => {
      if (!value || seen.has(value)) return
      seen.add(value)
      out.push({ value, label })
    }
    for (const provider of providers) {
      if (!provider.enabled) continue
      const seenModels = new Set<string>()
      for (const raw of [...provider.modelNames, ...Object.keys(provider.modelMap)]) {
        const model = raw.trim()
        if (!model || seenModels.has(model)) continue
        seenModels.add(model)
        push(`${provider.id}/${model}`, `${provider.name} · ${model}`)
      }
    }
    for (const group of routeGroups) {
      if (group.enabled) push(group.modelId, `路由组 · ${group.name}`)
    }
    return out
  }, [providers, routeGroups])

  const running = run?.status === 'running'
  const finishedCount = run
    ? run.targets.filter((target) => target.status === 'done' || target.status === 'canceled').length
    : 0

  const handleStart = async () => {
    if (selected.length === 0) {
      showToast('error', '请至少选择一个模型')
      return
    }
    if (selected.length > MAX_MODELS) {
      showToast('error', `一次最多检测 ${MAX_MODELS} 个模型`)
      return
    }
    setStarting(true)
    try {
      const created = await startFingerprintRun(selected)
      setRun(created)
      setExpanded(null)
      showToast('success', `已开始检测 ${created.targets.length} 个模型，每个模型 3 道题`)
    } catch (err) {
      showToast('error', `启动检测失败：${errorText(err)}`)
    } finally {
      setStarting(false)
    }
  }

  const handleCancel = async () => {
    if (!run || run.status !== 'running') return
    try {
      const next = await cancelFingerprintRun(run.id)
      setRun(next)
      showToast('success', '已请求取消检测，未开始的题目将不再请求')
    } catch (err) {
      showToast('error', `取消检测失败：${errorText(err)}`)
    }
  }

  const copyRunJson = async (target: FingerprintRun) => {
    const ok = await copyText(JSON.stringify(target, null, 2))
    if (ok) {
      showToast('success', '检测结果 JSON 已复制')
    } else {
      showToast('error', '复制检测结果失败：无法写入剪贴板')
    }
  }

  const handleDeleteHistory = async () => {
    const target = deleting
    if (!target) return
    setDeleting(null)
    try {
      await deleteFingerprintHistory(target.id)
      setHistory((prev) => prev.filter((item) => item.id !== target.id))
      showToast('success', '检测记录已删除')
    } catch (err) {
      showToast('error', `删除检测记录失败：${errorText(err)}`)
    }
  }

  const loadRun = (item: FingerprintRun) => {
    setRun(item)
    setExpanded(null)
  }

  const expandedTarget = expanded && run ? run.targets.find((target) => target.model === expanded) : undefined

  return (
    <div className={`anim ${styles.page}`}>
      <div className={styles.notice} role="note">
        <Info size={15} strokeWidth={1.8} aria-hidden="true" />
        <span>
          对所选模型发送同一组 3 道数值挑战（随机数偏好、大数乘法、递推序列），比较回答是否一致。结果只作为排查渠道模型替换或降级的证据，不能证明模型身份；每次检测会通过本机网关真实调用所选模型并消耗对应额度。
        </span>
      </div>

      <section className={styles.card} aria-labelledby="fingerprint-select-title">
        <div className={styles.cardHead}>
          <div>
            <h2 id="fingerprint-select-title" className={styles.cardTitle}>
              <Fingerprint size={16} strokeWidth={1.8} aria-hidden="true" />
              选择检测模型
            </h2>
            <p className={styles.cardSub}>
              可以选择同一模型的不同渠道，或官方渠道与可疑渠道一起对比；最多 {MAX_MODELS} 个模型。
            </p>
          </div>
        </div>
        <div className={styles.cardBody}>
          <MultiSelect
            label="检测模型"
            values={selected}
            onChange={setSelected}
            options={modelOptions}
            placeholder={selected.length ? `已选择 ${selected.length} 个模型` : '选择要检测的模型'}
            emptyText="暂无可用模型，请先启用供应商或创建路由组"
            size="md"
            width="full"
            disabled={running || starting}
          />
          <div className={styles.actionsRow}>
            <span className={styles.hint}>
              {challenges.length > 0
                ? `每轮 ${challenges.length} 道题：${challenges.map((item) => item.title).join('、')}`
                : '正在读取挑战题目…'}
            </span>
            <div className={styles.actionButtons}>
              {running ? (
                <Button type="button" variant="danger-soft" size="md" onClick={() => void handleCancel()}>
                  <Square size={13} strokeWidth={1.8} aria-hidden="true" />
                  取消检测
                </Button>
              ) : (
                <Button
                  type="button"
                  variant="primary"
                  size="md"
                  onClick={() => void handleStart()}
                  disabled={starting || selected.length === 0}
                >
                  <Play size={13} strokeWidth={1.9} aria-hidden="true" />
                  {starting ? '正在启动…' : '开始检测'}
                </Button>
              )}
            </div>
          </div>
        </div>
      </section>

      {run ? (
        <section className={styles.card} aria-labelledby="fingerprint-result-title">
          <div className={styles.cardHead}>
            <div>
              <h2 id="fingerprint-result-title" className={styles.cardTitle}>
                检测结果
                <span className={styles.statusTag} data-state={run.status}>
                  {RUN_STATUS_LABELS[run.status]}
                </span>
              </h2>
              <p className={styles.cardSub}>
                {run.status === 'running'
                  ? `正在检测… 已完成 ${finishedCount}/${run.targets.length} 个模型`
                  : `${formatTime(run.startedAtMs)} 开始 · ${run.targets.length} 个模型`}
              </p>
            </div>
            <Button type="button" variant="secondary" size="sm" onClick={() => void copyRunJson(run)}>
              <Copy size={13} strokeWidth={1.8} aria-hidden="true" />
              复制 JSON
            </Button>
          </div>

          <div className={styles.cardBody}>
            <div className={styles.tableWrap}>
              <table className={styles.resultTable}>
                <thead>
                  <tr>
                    <th scope="col">模型</th>
                    {challenges.map((challenge) => (
                      <th key={challenge.id} scope="col" title={challenge.prompt}>
                        {challenge.title}
                      </th>
                    ))}
                    <th scope="col" className={styles.actionCol}>
                      原始回复
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {run.targets.map((target) => {
                    const isExpanded = expanded === target.model
                    return (
                      <ResultRows
                        key={target.model}
                        target={target}
                        challenges={challenges}
                        expanded={isExpanded}
                        onToggle={() => setExpanded(isExpanded ? null : target.model)}
                      />
                    )
                  })}
                </tbody>
              </table>
            </div>

            {expandedTarget ? (
              <div className={styles.rawPanel}>
                <div className={styles.rawPanelHead}>
                  <strong>{expandedTarget.model}</strong>
                  <span>原始回复</span>
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    iconOnly
                    aria-label="收起原始回复"
                    title="收起"
                    onClick={() => setExpanded(null)}
                  >
                    <X size={14} strokeWidth={1.8} aria-hidden="true" />
                  </Button>
                </div>
                {challenges.map((challenge) => {
                  const sample = sampleFor(expandedTarget, challenge.id)
                  return (
                    <div key={challenge.id} className={styles.rawItem}>
                      <div className={styles.rawItemHead}>
                        <span>{challenge.title}</span>
                        <code title={challenge.prompt}>{challenge.prompt}</code>
                      </div>
                      <pre className={styles.rawPre}>
                        {sample
                          ? sample.ok
                            ? sample.raw
                            : `${sample.status ? `HTTP ${sample.status} · ` : ''}${sample.error ?? '请求失败'}`
                          : '未请求'}
                      </pre>
                    </div>
                  )
                })}
              </div>
            ) : null}

            {run.targets.length >= 2 && challenges.length > 0 ? (
              <div className={styles.matrixSection}>
                <div className={styles.matrixHead}>
                  <strong>一致性对比</strong>
                  <span>单元格为两个模型在三道题中「答案一致的题数 / 可比较题数」；只统计两边都成功解析出数字的题目。</span>
                </div>
                <div className={styles.tableWrap}>
                  <table className={`${styles.resultTable} ${styles.matrixTable}`}>
                    <thead>
                      <tr>
                        <th scope="col">模型</th>
                        {run.targets.map((target) => (
                          <th key={target.model} scope="col" title={target.model}>
                            {shortModelName(target.model)}
                          </th>
                        ))}
                      </tr>
                    </thead>
                    <tbody>
                      {run.targets.map((rowTarget) => (
                        <tr key={rowTarget.model}>
                          <th scope="row" title={rowTarget.model}>
                            {shortModelName(rowTarget.model)}
                          </th>
                          {run.targets.map((colTarget) => {
                            if (rowTarget.model === colTarget.model) {
                              return (
                                <td key={colTarget.model} className={styles.matrixCell}>
                                  <span className={styles.cellMuted}>—</span>
                                </td>
                              )
                            }
                            const score = compareTargets(rowTarget, colTarget, challenges)
                            if (score.comparable === 0) {
                              return (
                                <td key={colTarget.model} className={styles.matrixCell}>
                                  <span className={styles.cellMuted} title="没有可比较的成功回答">
                                    —
                                  </span>
                                </td>
                              )
                            }
                            const tone =
                              score.matches === score.comparable
                                ? 'same'
                                : score.matches === 0
                                  ? 'diff'
                                  : 'partial'
                            return (
                              <td key={colTarget.model} className={styles.matrixCell}>
                                <span
                                  className={styles.scoreChip}
                                  data-tone={tone}
                                  title={`一致 ${score.matches} 题 / 可比较 ${score.comparable} 题`}
                                >
                                  {score.matches}/{score.comparable}
                                </span>
                              </td>
                            )
                          })}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </div>
            ) : null}
          </div>
        </section>
      ) : null}

      <section className={styles.card} aria-labelledby="fingerprint-history-title">
        <div className={styles.cardHead}>
          <div>
            <h2 id="fingerprint-history-title" className={styles.cardTitle}>
              历史记录
              {history.length > 0 ? <span className={styles.countBadge}>{history.length}</span> : null}
            </h2>
            <p className={styles.cardSub}>
              保留最近 50 次已完成的检测；记录包含原始回复，复制或分享前请留意隐私。
            </p>
          </div>
        </div>
        <div className={styles.cardBody}>
          {history.length === 0 ? (
            <p className={styles.placeholder}>还没有已完成的检测记录。</p>
          ) : (
            <div className={styles.historyList}>
              {history.map((item) => (
                <article key={item.id} className={styles.historyRow}>
                  <div className={styles.historyMain}>
                    <strong>{formatTime(item.startedAtMs)}</strong>
                    <span className={styles.historyMeta}>
                      {item.targets.length} 个模型 ·{' '}
                      {item.targets
                        .slice(0, 3)
                        .map((target) => target.model)
                        .join('、')}
                      {item.targets.length > 3 ? ' 等' : ''}
                    </span>
                  </div>
                  <div className={styles.historyActions}>
                    <Button
                      type="button"
                      variant="secondary"
                      size="sm"
                      onClick={() => loadRun(item)}
                      disabled={running}
                    >
                      载入
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      iconOnly
                      aria-label="复制检测结果 JSON"
                      title="复制 JSON"
                      onClick={() => void copyRunJson(item)}
                    >
                      <Copy size={14} strokeWidth={1.8} aria-hidden="true" />
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      iconOnly
                      aria-label="删除检测记录"
                      title="删除"
                      onClick={() => setDeleting(item)}
                      disabled={running}
                    >
                      <Trash2 size={15} strokeWidth={1.7} aria-hidden="true" />
                    </Button>
                  </div>
                </article>
              ))}
            </div>
          )}
        </div>
      </section>

      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => {
          if (!open) setDeleting(null)
        }}
        title="删除检测记录"
        description={
          deleting
            ? `删除 ${formatTime(deleting.startedAtMs)} 的检测记录（${deleting.targets.length} 个模型）后不可恢复。`
            : ''
        }
        confirmLabel="删除记录"
        onConfirm={() => void handleDeleteHistory()}
        onCancel={() => setDeleting(null)}
      />
    </div>
  )
}

function shortModelName(model: string): string {
  const parts = model.split('/')
  if (parts.length <= 2) return model
  return parts.slice(-2).join('/')
}

interface ResultRowsProps {
  target: FingerprintTarget
  challenges: FingerprintChallenge[]
  expanded: boolean
  onToggle: () => void
}

function ResultRows({ target, challenges, expanded, onToggle }: ResultRowsProps) {
  return (
    <>
      <tr>
        <td className={styles.modelCell}>
          <div className={styles.modelCellMain}>
            <code title={target.model}>{target.model}</code>
            <span className={styles.targetStatus} data-status={target.status}>
              {TARGET_STATUS_LABELS[target.status]}
            </span>
          </div>
        </td>
        {challenges.map((challenge) => {
          const sample = sampleFor(target, challenge.id)
          return (
            <td key={challenge.id} className={styles.answerTd}>
              <SampleCell sample={sample} challenge={challenge} targetStatus={target.status} />
            </td>
          )
        })}
        <td className={styles.actionCol}>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            iconOnly
            aria-label={expanded ? '收起原始回复' : '查看原始回复'}
            title={expanded ? '收起原始回复' : '查看原始回复'}
            onClick={onToggle}
            disabled={target.samples.length === 0}
          >
            {expanded ? (
              <ChevronUp size={14} strokeWidth={1.8} aria-hidden="true" />
            ) : (
              <ChevronDown size={14} strokeWidth={1.8} aria-hidden="true" />
            )}
          </Button>
        </td>
      </tr>
    </>
  )
}

interface SampleCellProps {
  sample: FingerprintSample | undefined
  challenge: FingerprintChallenge
  targetStatus: FingerprintTarget['status']
}

function SampleCell({ sample, challenge, targetStatus }: SampleCellProps) {
  if (!sample) {
    if (targetStatus === 'pending' || targetStatus === 'running') {
      return <span className={styles.cellMuted}>{TARGET_STATUS_LABELS[targetStatus]}</span>
    }
    return <span className={styles.cellMuted}>—</span>
  }
  if (!sample.ok) {
    return (
      <span className={styles.cellError} title={sample.error ?? '请求失败'}>
        失败
      </span>
    )
  }
  const answer = sample.answer ?? '无数字'
  const expected = challenge.expectedAnswer
  const matched = expected === undefined ? null : sample.answer === expected
  return (
    <span
      className={styles.answerCell}
      data-match={matched === null ? undefined : matched ? 'true' : 'false'}
      title={`耗时 ${sample.latencyMs} ms${expected ? ` · 期望答案 ${expected}` : ''}`}
    >
      {matched === null ? null : matched ? (
        <Check size={13} strokeWidth={2.2} aria-hidden="true" />
      ) : (
        <X size={13} strokeWidth={2.2} aria-hidden="true" />
      )}
      <code>{answer}</code>
    </span>
  )
}
