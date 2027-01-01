<script setup lang="ts">
defineProps<{ disabled?: boolean; autofocus?: boolean; label?: string }>()
const username = defineModel<string>({ required: true })
</script>

<template>
  <label class="field">{{ label || '用户名' }}
    <input v-model="username" class="control" required autocomplete="username" autocapitalize="none" spellcheck="false"
      :disabled="disabled" :autofocus="autofocus" pattern="[\p{L}\p{N}._\-]{1,32}"
      title="1～32 个字符，允许字母、汉字、数字、点、下划线和连字符，区分大小写" />
  </label>
</template>
