<script setup lang="ts">
import { Folder, FolderPlus, SquareTerminal, X } from 'lucide-vue-next'
import { desktop } from './bridge'

const roots = defineModel<string[]>('roots', { required: true })
const shell = defineModel<boolean>('shell', { required: true })
defineProps<{ disabled: boolean }>()
const emit = defineEmits<{ error: [message: string] }>()
async function add() {
  try {
    const selected = await desktop.folders()
    roots.value = [...new Set([...roots.value, ...selected])]
  } catch { emit('error', '无法打开目录选择器，请重试') }
}
</script>

<template>
  <section class="access">
    <div class="row spread">
      <h3>授权目录 <span v-if="roots.length" class="muted count">{{ roots.length }}</span></h3>
      <button v-if="roots.length && !disabled" type="button" class="link" data-testid="add-root" @click="add"><FolderPlus/>添加目录</button>
    </div>
    <div v-if="roots.length" class="box roots">
      <div v-for="dir in roots" :key="dir" class="row entry">
        <Folder class="blue"/><code class="grow">{{ dir }}</code>
        <button type="button" v-if="!disabled" class="icon" :aria-label="'移除 ' + dir" title="移除授权目录" @click="roots = roots.filter(path => path !== dir)"><X/></button>
      </div>
    </div>
    <button type="button" v-else data-testid="add-root" class="choose" :disabled="disabled" @click="add">
      <FolderPlus/>选择项目目录<span class="muted">可多选</span>
    </button>
    <label class="row terminal">
      <SquareTerminal/>
      <span class="grow"><strong>普通 Shell</strong><small>开启后可从网页以当前系统用户的权限执行命令，范围不限于授权目录。</small></span>
      <input type="checkbox" class="toggle" role="switch" data-testid="shell" v-model="shell" :disabled="disabled" aria-label="普通 Shell">
    </label>
  </section>
</template>
