<script setup lang="ts">
import { computed } from 'vue'

const props = defineProps<{ text: string; query: string }>()
const parts = computed(() => {
  const literal = props.query.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  // 捕获组保留原文中的大小写；奇数项是命中片段，全部由 Vue 作为文本渲染。
  return literal ? props.text.split(new RegExp(`(${literal})`, 'iu')) : [props.text]
})
</script>
<template>
  <template v-for="(part, i) in parts" :key="i"><mark v-if="i % 2">{{ part }}</mark><template v-else>{{ part }}</template></template>
</template>
<style scoped>
mark { background:color-mix(in srgb,var(--warning) 22%,transparent); color:inherit; border-radius:2px; font-weight:600; }
</style>
