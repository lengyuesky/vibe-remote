import type { Message, Session, TokenCounts } from './groups'

// 流式消息是整条替换，不是待累加的增量。只估算末尾这一步的可见文本，
// 不读入工具结果、历史对话或隐藏推理，也不把估值写进会话用量。
export function estimateStepOutput(messages: readonly Message[], reportedStep?: string) {
  const last = messages.at(-1)
  if (!last) return 0
  const step = last.assistantTurn || last.id
  if (step === reportedStep) return 0
  let units = 0
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i]
    if ((m.assistantTurn || m.id) !== step || (m.role !== 'assistant' && m.role !== 'reasoning')) break
    // 粗估：约 4 个 ASCII 字符或 1 个非 ASCII 码点对应一个 Token。
    for (const char of m.text) units += char.charCodeAt(0) < 128 ? 1 : 4
  }
  return Math.ceil(units / 4)
}

function preciseK(value: number) {
  return Number.isFinite(value) && value >= 0 ? `${value / 1000}k` : '—'
}
function tokens(value: number) {
  return Number.isFinite(value) && value >= 0 ? `${Math.round(value / 1000)}k` : '—'
}
function exactTokens(value: number) {
  return Number.isFinite(value) && value >= 0 ? value.toLocaleString('zh-CN') : '—'
}
function formatSpeed(value?: number) {
  if (value == null || !Number.isFinite(value) || value <= 0) return ''
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} tok/s`
}
function countsText(counts: TokenCounts, format: typeof tokens) {
  return `输入 ${format(counts.input)} · 输出 ${format(counts.output)} · 合计 ${format(counts.total)} Token`
}

export function sessionUsage(session?: Pick<Session, 'agent' | 'usage'>) {
  const u = session?.usage
  if (!u) return
  const context = u.context && u.context > 0 && Number.isFinite(u.context) ? u.context : undefined
  let current = u.total && u.total > 0 && Number.isFinite(u.total) ? u : undefined
  let cumulative = u.cumulative
  if (session.agent === 'codex' && current) {
    // 旧接入端和离线缓存可能把整线程累计放在顶层，甚至同时放在 cumulative。
    const confirmed = u.source === 'last' || (cumulative && current.total < cumulative.total)
    if (!confirmed || (context && (current.total > context || current.input + current.output > context))) {
      if (!cumulative && u.source !== 'last') cumulative = current
      current = undefined
    }
  }
  if (!current && !cumulative && !(session.agent === 'codex' && context)) return
  const speed = current && formatSpeed(u.speed)
  const display = session.agent === 'codex' ? preciseK : tokens
  const summary = (format: typeof tokens, speedLabel = '') => {
    const parts = [current ? countsText(current, format) : '当前上下文未知']
    if (context) parts.push(`窗口 ${format(context)}`)
    if (speed) parts.push(speedLabel + speed)
    return parts.join(' · ')
  }
  let title = summary(exactTokens, '速度 ')
  if (cumulative?.total && cumulative.total !== current?.total) {
    title += `（会话累计：${countsText(cumulative, exactTokens)}）`
  }
  return {
    text: summary(display), title,
    lastContext: [current && `上次合计 ${display(current.total)}`, context && `窗口 ${display(context)}`].filter(Boolean).join(' · '),
    percent: current && context ? current.total / context * 100 : null,
  }
}
