// Node 22.18+：node --test web/tests/usage.test.mjs
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { estimateStepOutput, sessionUsage } from '../src/usage.ts'

const cumulative = { input: 5494000, output: 58000, total: 5552000 }
const last = { input: 210000, output: 1000, total: 211000 }
const codex = usage => sessionUsage({ agent: 'codex', usage: { context: 828000, ...usage } })

test('旧接入端、离线缓存和仅有累计的快照不会将累计作为当前上下文', () => {
  for (const usage of [cumulative, { ...cumulative, cumulative, speed: 58000 }, { cumulative }]) {
    const view = codex(usage)
    assert.equal(view.text, '当前上下文未知 · 窗口 828k')
    assert.equal(view.percent, null)
    assert.match(view.title, /会话累计：输入 5,494,000 · 输出 58,000 · 合计 5,552,000 Token/)
  }
  assert.equal(codex({ ...last, cumulative: last }).percent, null)
  assert.equal(codex({ ...cumulative, source: 'last' }).percent, null)
  assert.equal(codex({ ...cumulative, total: 12050, cumulative }).percent, null)
})

test('旧版已分离的当次用量与新版首轮均可用，窗口上限为有效值', () => {
  for (const usage of [{ ...last, cumulative }, { ...last, source: 'last', cumulative: last }, { ...last, source: 'last' }]) {
    const view = codex(usage)
    assert.equal(view.text, '输入 210k · 输出 1k · 合计 211k Token · 窗口 828k')
    assert.equal(view.percent.toFixed(1), '25.5')
  }
  assert.equal(codex({ ...last, context: 211000, source: 'last' }).percent, 100)
  assert.equal(codex({ ...last, context: null, source: 'last' }).percent, null)
})

test('本步估算只计可见输出，整条替换不累加，真实上报立即取代估算', () => {
  const messages = [
    { id: 'old', role: 'assistant', text: '历史消息', assistantTurn: 's1' },
    { id: 'u', role: 'user', text: '新问题' },
    { id: 'r', role: 'reasoning', text: '摘要', assistantTurn: 's2' },
    { id: 'a', role: 'assistant', text: 'test', assistantTurn: 's2' },
  ]
  assert.equal(estimateStepOutput(messages, 's1'), 3)
  messages[3].text = 'test中文😊'
  assert.equal(estimateStepOutput(messages, 's1'), 6)
  assert.equal(estimateStepOutput(messages, 's2'), 0)
  messages.push({ id: 'cmd', role: 'tool', text: '工具输出'.repeat(100), assistantTurn: 's2' })
  assert.equal(estimateStepOutput(messages), 0)
  messages.push({ id: 'next', role: 'assistant', text: '回答' })
  assert.equal(estimateStepOutput(messages, 's2'), 2)
  assert.equal(estimateStepOutput(messages, 'next'), 0)
  assert.equal(estimateStepOutput([]), 0)
  assert.equal(codex({ input: 12345, output: 7, total: 12352, source: 'last' }).text,
    '输入 12.345k · 输出 0.007k · 合计 12.352k Token · 窗口 828k')
})

test('其他接入端保留原用量和速度，无数据时不显示用量栏', () => {
  assert.equal(sessionUsage({ agent: 'codex', usage: null }), undefined)
  const view = sessionUsage({ agent: 'pi', usage: { ...last, context: 400000, speed: 42 } })
  assert.equal(view.text, '输入 210k · 输出 1k · 合计 211k Token · 窗口 400k · 42.0 tok/s')
  assert.equal(view.percent, 52.75)
})
