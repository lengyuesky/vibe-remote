<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { RefreshCw } from 'lucide-vue-next'
import { rpc } from '../bridge'
import type { Options } from '../groups'
import { errorText } from '../ui'

type Catalog = {
  models: { model: string; efforts: string[] | null; defaultEffort?: string }[]
  defaultModel: string | null
  defaultEffort: string | null
}
const props = defineProps<{ hostId: string; agent: string; cwd?: string; models?: string[]; running?: boolean }>()
const options = defineModel<Options>({ required: true })
const catalog = ref<Catalog>()
const loading = ref(false)
const error = ref('')
const refresh = ref(0)
const manual = ref(false)
const resetEffort = ref(false)
const levels: Record<string, string> = {
  none: '关闭', off: '关闭', minimal: '最低', low: '低', medium: '中', high: '高', xhigh: '极高', max: '最大',
}
const fallbackEfforts: Record<string, string[]> = {
  codex: ['none', 'minimal', 'low', 'medium', 'high', 'xhigh'],
  claude: ['low', 'medium', 'high', 'xhigh', 'max'],
  opencode: ['none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'],
  pi: ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'],
}
function normalizeModel(agent: string, raw?: string | null) {
  const value = (raw || '').trim()
  if (!value || agent !== 'opencode') return value
  const idx = value.indexOf('#')
  if (idx > 0 && idx < value.length - 1) {
    const variant = value.slice(idx + 1)
    if (!variant.includes('/') && !/\s/.test(variant)) return value.slice(0, idx)
  }
  return value
}

watch(options, () => { manual.value = false; resetEffort.value = false })

watch([() => props.hostId, () => props.agent, () => props.cwd, refresh], async ([host, agent, cwd], _, onCleanup) => {
  let stale = false
  onCleanup(() => { stale = true })
  catalog.value = undefined
  error.value = ''
  loading.value = true
  try {
    const result = await rpc<Catalog>(host, 'agent.models', { agent, cwd })
    if (!stale) catalog.value = result
  } catch (err) {
    if (!stale) error.value = errorText(err)
  } finally {
    if (!stale) loading.value = false
  }
}, { immediate: true })

const defaultModel = computed(() => normalizeModel(props.agent, catalog.value?.defaultModel))
const models = computed(() => {
  const source = catalog.value?.models.map(m => normalizeModel(props.agent, m.model)) ?? props.models?.map(m => normalizeModel(props.agent, m)) ?? []
  const names = new Set(source.filter(Boolean))
  const current = normalizeModel(props.agent, options.value.model)
  if (current) names.add(current)
  return [...names]
})
const choice = computed({
  get: () => manual.value ? '-' : normalizeModel(props.agent, options.value.model),
  set(value: string) {
    // 模型 ID 不能以短横线开头。
    manual.value = value === '-'
    if (!manual.value) options.value.model = value || undefined
  },
})
const model = computed(() => normalizeModel(props.agent, options.value.model) || defaultModel.value)
const entry = computed(() => catalog.value?.models.find(m => normalizeModel(props.agent, m.model) === model.value))
const defaultEffort = computed(() => entry.value?.defaultEffort ??
  (model.value === defaultModel.value ? catalog.value?.defaultEffort : undefined))
const efforts = computed(() => {
  if (entry.value?.efforts) return entry.value.efforts
  const fallback = [...(fallbackEfforts[props.agent] || [])]
  // 刷新中或 CLI 未提供能力信息时，保留当前会话已有的强度。
  const selected = options.value.effort
  if (selected && !fallback.includes(selected)) fallback.push(selected)
  return fallback
})
watch(() => entry.value?.efforts, available => {
  if (available && options.value.effort && !available.includes(options.value.effort)) {
    options.value.effort = undefined
    resetEffort.value = true
  }
})
</script>
<template>
  <div class="form-grid">
    <div class="field model">
      <div class="row spread">
        <strong>模型</strong>
        <button class="row small muted refresh" type="button" :disabled="loading" @click="refresh++">
          <RefreshCw :class="{ spin: loading }" />{{ loading ? '正在读取本机模型…' : '刷新模型' }}
        </button>
      </div>
      <select class="control" aria-label="模型" v-model="choice">
        <option value="">{{ agent === 'opencode' ? '沿用 OpenCode 设置' : '本机默认' }}{{ defaultModel ? ' · ' + defaultModel : '' }}</option>
        <option v-for="name in models" :key="name" :value="name">{{ name }}</option>
        <option value="-">手动填写…</option>
      </select>
      <input v-if="manual" v-model.trim="options.model" aria-label="模型名称" class="control" :placeholder="agent === 'opencode' ? '服务商/模型 ID' : '输入模型 ID，留空沿用本机默认'" maxlength="250" spellcheck="false" />
      <p v-if="error" class="small warning" role="status">{{ error }}。可手动填写模型 ID。</p>
      <p v-else-if="!cwd" class="small muted">项目信任前只读取用户级模型配置。</p>
    </div>
    <label class="field model">思考强度
      <select class="control" aria-label="思考强度" v-model="options.effort" :disabled="!efforts.length" @change="resetEffort = false">
        <option :value="undefined">{{ !efforts.length ? '此模型不支持调整' : defaultEffort ? '本机默认 · ' + defaultEffort : agent === 'opencode' ? '沿用 OpenCode 设置' : '沿用本机默认' }}</option>
        <option v-for="e in efforts" :key="e" :value="e">{{ levels[e] ? levels[e] + ' · ' + e : e }}</option>
      </select>
      <span v-if="agent === 'opencode'" class="small muted">可用强度由模型和 ACP 版本决定。留空时沿用原生会话设置。</span>
      <span v-if="resetEffort" class="small muted" role="status">此模型不支持原来的强度，已恢复默认。</span>
    </label>
    <label v-if="agent === 'codex' || agent === 'claude'" class="field">权限模式
      <select class="control" v-model="options.permission" :disabled="running">
        <option :value="undefined">沿用本机默认</option>
        <template v-if="agent === 'codex'">
          <option value="on-request">按请求审批</option>
          <option value="untrusted">审批未受信任的命令</option>
        </template>
        <template v-else>
          <option value="manual">手动审批</option><option value="plan">计划模式</option><option value="acceptEdits">接受编辑</option>
        </template>
      </select>
    </label>
    <label v-if="agent === 'codex'" class="field">沙箱
      <select class="control" v-model="options.sandbox" :disabled="running">
        <option :value="undefined">沿用本机默认</option>
        <option value="read-only">只读</option><option value="workspace-write">工作区可写</option>
      </select>
    </label>
  </div>
</template>
<style scoped>
.model { grid-column: 1 / -1; overflow-wrap: anywhere; }
.refresh { gap: 5px; padding: 4px; }
.refresh:enabled:hover { color: var(--accent); }
.refresh svg { width: 13px; height: 13px; }
</style>
