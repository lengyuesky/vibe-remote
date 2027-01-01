<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { X } from 'lucide-vue-next'
const props = withDefaults(defineProps<{ title: string; width?: number; busy?: boolean; panelClass?: string }>(), { width: 480 })
const emit = defineEmits<{ close: [] }>()
const panel = ref<HTMLElement>()
let prior: HTMLElement | null
function close() { if (!props.busy) emit('close') }
function key(e: KeyboardEvent) {
  const dialogs = document.querySelectorAll('[role="dialog"]')
  if (e.isComposing || dialogs[dialogs.length - 1] !== panel.value) return
  if (e.key === 'Escape') { e.stopPropagation(); close() }
  if (e.key !== 'Tab') return
  const focusable = Array.from(panel.value?.querySelectorAll<HTMLElement>('a[href],summary,button:not(:disabled),input:not(:disabled),textarea:not(:disabled),select:not(:disabled)') || []).filter(el => el.offsetWidth)
  const start = focusable[0]
  const end = focusable.at(-1)
  if (e.shiftKey && (document.activeElement === start || document.activeElement === panel.value)) { end?.focus(); e.preventDefault() }
  else if (!e.shiftKey && document.activeElement === end) { start?.focus(); e.preventDefault() }
}
onMounted(() => {
  prior = document.activeElement as HTMLElement | null
  const target = panel.value?.querySelector<HTMLElement>('[autofocus]') || panel.value
  target?.focus()
  document.addEventListener('keydown', key)
})
onBeforeUnmount(() => {
  document.removeEventListener('keydown', key)
  prior?.focus({ preventScroll: true })
})
</script>

<template>
  <Teleport to="body">
    <div class="veil" :class="panelClass" @click.self="close">
      <section class="dialog" ref="panel" role="dialog" aria-modal="true" :aria-label="title" tabindex="-1" :style="{ width: width + 'px' }">
        <header class="dialog-head"><slot name="heading"><h2>{{ title }}</h2></slot><button class="icon" aria-label="关闭" :disabled="busy" @click="close"><X /></button></header>
        <div class="dialog-body"><slot /></div>
        <footer v-if="$slots.actions" class="dialog-foot"><slot name="actions" /></footer>
      </section>
    </div>
  </Teleport>
</template>
