<script setup lang="ts">
import { ref } from 'vue'
defineProps<{ disabled?: boolean; allowRecovery?: boolean }>()
const code = defineModel<string>({ required: true })
const recovery = ref(false)
const field = ref<HTMLInputElement>()
function switchMethod() {
  recovery.value = !recovery.value
  code.value = ''
  field.value?.focus()
}
</script>

<template>
  <div class="field">
    <div class="row spread wrap">
      <label for="verification-code">{{ recovery ? '一次性恢复码' : '动态验证码' }}</label>
      <button v-if="allowRecovery" type="button" class="link small" :disabled="disabled" @click="switchMethod">
        {{ recovery ? '使用动态验证码' : '使用恢复码' }}
      </button>
    </div>
    <input id="verification-code" ref="field" class="control" v-model="code" required :disabled="disabled"
      :type="recovery ? 'password' : 'text'" :inputmode="recovery ? 'text' : 'numeric'" :maxlength="recovery ? 64 : 6"
      :pattern="recovery ? undefined : '[0-9]{6}'" :autocomplete="recovery ? 'off' : 'one-time-code'"
      :placeholder="recovery ? '输入一枚未使用的恢复码' : '输入验证器中的 6 位数字'" />
  </div>
</template>
