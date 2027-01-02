import type { ViewId } from '@/types'

export interface ViewMeta {
  label: string
  title: string
  subtitle: string
}

export const VIEWS: Record<ViewId, ViewMeta> = {
  providers: {
    label: '供应商',
    title: '供应商',
    subtitle: '管理上游供应商、密钥与模型配置，客户端统一通过本地网关转发。',
  },
  routes: {
    label: '路由组',
    title: '路由组',
    subtitle: '把多个模型候选组合成一个虚拟模型，按顺序或轮询自动回退。',
  },
  agents: {
    label: '智能体',
    title: '智能体',
    subtitle: '检测本机 Claude Code、Codex、Gemini CLI、Pi、Qoder、ZCode 与 WorkBuddy，接入 AgentX 网关并统一选择模型。',
  },
  gateway: {
    label: '网关',
    title: '网关',
    subtitle: '配置客户端接入方式，管理网关监听、API Key 与请求超时。',
  },
  sessions: {
    label: '会话',
    title: '会话',
    subtitle: '查看本机 Agent 会话记录，按 Agent、模型与 Token 消耗汇总。',
  },
  usage: {
    label: '用量',
    title: '用量',
    subtitle: '查看请求量、Token 消耗、缓存命中与响应表现，回顾用量趋势与每日活跃分布。',
  },
  fingerprint: {
    label: '指纹检测',
    title: '模型指纹检测',
    subtitle: '对多个模型发送同一组数值挑战，对比回答一致性，辅助排查渠道模型替换或降级。',
  },
  settings: {
    label: '设置',
    title: '设置',
    subtitle: '调整外观、启动与托盘、数据隐私、网络、通知和维护选项。',
  },
}
