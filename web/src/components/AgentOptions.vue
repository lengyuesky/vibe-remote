<script setup lang="ts">
import { useId } from 'vue'
import type { Options } from '../groups'
defineProps<{ agent: string; models?: string[] }>()
const options = defineModel<Options>({ required: true })
const listId = useId()
</script>
<template>
  <div class="form-grid">
    <label class="field">模型<input v-model.trim="options.model" class="control" placeholder="沿用本机默认" :list="listId" /></label>
    <datalist :id="listId"><option v-for="m of models" :key="m" :value="m" /></datalist>
    <label class="field">推理强度
      <select class="control" v-model="options.effort">
        <option :value="undefined">沿用本机默认</option>
        <option v-for="e in agent === 'codex' ? ['none','minimal','low','medium','high','xhigh'] : ['low','medium','high','xhigh','max']" :key="e" :value="e">{{ e }}</option>
      </select>
    </label>
    <label class="field">权限模式
      <select class="control" v-model="options.permission">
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
      <select class="control" v-model="options.sandbox">
        <option :value="undefined">沿用本机默认</option>
        <option value="read-only">只读</option><option value="workspace-write">工作区可写</option>
      </select>
    </label>
  </div>
</template>
