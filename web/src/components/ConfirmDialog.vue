<script setup lang="ts">
import { onBeforeUnmount, ref, useId, watch } from 'vue'
import { cancelDialogs, currentDialog as dialog, finishDialog } from '../dialog'
import Modal from './Modal.vue'

const messageId = useId()
const errorId = useId()
const field = ref<HTMLInputElement | HTMLTextAreaElement>()
const value = ref('')
const error = ref('')
watch(dialog, request => {
  value.value = request?.input?.initialValue ?? ''
  error.value = ''
}, { immediate: true })
onBeforeUnmount(cancelDialogs)

function submit() {
  error.value = dialog.value?.input?.validate?.(value.value) || ''
  if (error.value) field.value?.focus()
  else finishDialog(value.value)
}
function enter(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return
  if (event.target instanceof HTMLTextAreaElement && !event.metaKey && !event.ctrlKey) return
  event.preventDefault()
  if (!event.repeat) submit()
}
</script>

<template>
  <Modal v-if="dialog" :key="dialog.id" :title="dialog.title" :described-by="dialog.message ? messageId : undefined"
    :width="dialog.input?.multiline ? 550 : 430" panel-class="confirm-dialog" @close="finishDialog(null)">
    <div class="stack">
      <p v-if="dialog.message" :id="messageId" class="message">{{ dialog.message }}</p>
      <label v-if="dialog.input" class="field" @keydown.enter="enter" @input="error = ''">
        {{ dialog.input.label || dialog.title }}
        <textarea v-if="dialog.input.multiline" ref="field" v-model="value" class="control" rows="5" autofocus
          :placeholder="dialog.input.placeholder" :aria-invalid="!!error" :aria-describedby="error ? errorId : undefined" />
        <input v-else ref="field" v-model="value" class="control" autofocus :placeholder="dialog.input.placeholder"
          :aria-invalid="!!error" :aria-describedby="error ? errorId : undefined" />
      </label>
      <p v-if="error" :id="errorId" class="note error" role="alert">{{ error }}</p>
    </div>
    <template #actions>
      <span v-if="dialog.input?.multiline" class="small muted grow">Ctrl / ⌘ + Enter 确认</span>
      <button class="btn" @click="finishDialog(null)">{{ dialog.cancelText || '取消' }}</button>
      <button class="btn primary" :class="{ danger: dialog.danger }" :autofocus="!dialog.input" @keydown.enter="enter" @click="submit">{{ dialog.confirmText || '确认' }}</button>
    </template>
  </Modal>
</template>

<style scoped>
.message { white-space: pre-wrap; overflow-wrap: anywhere; line-height: 1.7; }
.primary.danger { --primary: var(--danger); }
</style>
