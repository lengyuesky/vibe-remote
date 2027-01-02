<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ChevronDown, Copy, FilePenLine, FileText, Layers, Search, SquareTerminal, Wrench } from 'lucide-vue-next'
import type { Message } from '../groups'
import { copyText, prefs } from '../ui'
import ReviewText from './ReviewText.vue'

const props = defineProps<{ tools: Message[] }>()
const emit = defineEmits<{ expand: [] }>()
const expanded = ref(!prefs.collapseTools)
// 记录手动切换的条目，流式更新和同一组新增调用时保留展开状态。
const overrides = ref(new Map<string, boolean>())
watch(() => prefs.collapseTools, collapsed => {
  expanded.value = !collapsed
  overrides.value.clear()
})
function isOpen(id: string) { return overrides.value.get(id) ?? !prefs.collapseTools }
function toggle(id: string) {
  const open = !isOpen(id)
  overrides.value.set(id, open)
  if (open) {
    emit('expand')
    expanded.value = true
  }
}
function toggleGroup() {
  if (!expanded.value) emit('expand')
  expanded.value = !expanded.value
}
function toolIcon(name: string) {
  if (/终端|命令|bash|shell|exec_command|commandExecution/i.test(name)) return SquareTerminal
  if (/搜索|查找|search|grep|glob|^find$/i.test(name)) return Search
  if (/文件变更|写入|修改|编辑|write|edit|patch|diff/i.test(name)) return FilePenLine
  if (/读取|查看文件|read|list_files|^ls$/i.test(name)) return FileText
  return Wrench
}
function describe(msg: Message) {
  const title = msg.title?.trim() || '工具调用'
  const failed = /^工具失败( · |$)|^终端 · (failed|declined|cancelled)$/.test(title)
  const running = /^执行工具( · |$)|^终端 · inProgress$/.test(title)
  const name = title.replace(/^终端 · (completed|inProgress|failed|declined|cancelled)$/, '终端')
    .replace(/^(工具结果|工具失败|执行工具) · /, '').replace(/^工具失败$/, '工具结果')
  // 组内用命令首行或变更文件区分同名调用，不预览命令输出或整段参数。
  const hint = name === '终端' && msg.text.startsWith('$ ') ? msg.text.slice(2, 162).split('\n', 1)[0]
    : name === '文件变更' ? msg.text.slice(0, 160).split('\n', 1)[0] : ''
  return { msg, name, icon: toolIcon(name), failed, running, hint }
}
const rows = computed(() => props.tools.map(describe))
const names = computed(() => [...new Set(rows.value.map(row => row.name))].slice(0, 3).join('、'))
const failures = computed(() => rows.value.filter(row => row.failed).length)
const running = computed(() => rows.value.some(row => row.running))
</script>

<template>
  <div class="tools">
    <button v-if="rows.length > 1" class="tool-toggle group" :aria-expanded="expanded" @click="toggleGroup">
      <Layers /><span>{{ rows.length }} 条工具记录</span>
      <span class="grow ellipsis subtle">{{ names }}</span>
      <span v-if="failures" class="danger">{{ failures }} 条失败</span>
      <span v-if="running" class="accent">运行中</span><ChevronDown />
    </button>
    <template v-if="rows.length === 1 || expanded">
      <div v-for="{msg, name, icon, failed, running: active, hint} in rows" :key="msg.id" class="tool-item">
        <button class="tool-toggle" :aria-expanded="isOpen(msg.id)" @click="toggle(msg.id)">
          <component :is="icon" />
          <span class="ellipsis grow" :title="msg.title">{{ name }}<span v-if="rows.length > 1 && hint" class="mono subtle"> · {{ hint }}</span></span>
          <span v-if="failed" class="danger">失败</span>
          <span v-else-if="active" class="accent">运行中</span><ChevronDown />
        </button>
        <div v-if="isOpen(msg.id)" class="tool-content">
          <div class="row small"><strong class="grow">{{ msg.title || '工具调用' }}</strong>
            <button class="icon" title="复制工具内容" aria-label="复制工具内容" @click="copyText(msg.text)"><Copy /></button>
          </div>
          <ReviewText :text="msg.text" aria-label="工具内容" />
        </div>
      </div>
    </template>
  </div>
</template>

<style scoped>
.tools { background: var(--panel); border: 1px solid var(--border); border-radius: 9px; }
.tool-toggle { width: 100%; display: flex; align-items: center; gap: 8px; min-height: 34px; padding: 5px 11px; font-size: 12px; text-align: left; white-space: nowrap; color: var(--muted); }
.tool-toggle:hover { background: var(--hover); }
.tool-toggle svg { width: 14px; height: 14px; }
.tool-toggle[aria-expanded=true] svg:last-child { transform: rotate(180deg); }
.tools > * + .tool-item { border-top: 1px solid var(--border); }
.group ~ .tool-item .tool-toggle { padding-left: 20px; }
.tool-content { padding: 0 11px 10px; overflow-wrap: anywhere; }
.tool-content pre { margin-top: 5px; max-height: min(44dvh, 420px); overflow: auto; white-space: pre-wrap; font-size: 12px; line-height: 1.65; }
html[data-density=compact] .tool-toggle { min-height: 26px; }
html[data-touch] .tool-toggle { min-height: 44px; gap: 6px; padding-inline: 9px; }
</style>
