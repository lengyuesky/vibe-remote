<script setup lang="ts">
import { computed } from 'vue'

const props = defineProps<{ text: string }>()
// 只按行首标记着色，原样保留换行和空白；合并连续同色行，避免长输出逐行创建节点。
const runs = computed(() => {
  const result: { color: string; text: string }[] = []
  for (const line of props.text.match(/[^\n]*\n|[^\n]+$/g) || []) {
    const color = line.startsWith('+') ? 'success' : line.startsWith('-') ? 'danger'
      : line.startsWith('@@') || line.startsWith('$') ? 'accent' : ''
    const last = result.at(-1)
    if (last?.color === color) last.text += line
    else result.push({ color, text: line })
  }
  return result
})
</script>
<template>
  <pre dir="ltr" tabindex="0"><span v-for="(run, i) of runs" :key="i" :class="run.color">{{ run.text }}</span></pre>
</template>
