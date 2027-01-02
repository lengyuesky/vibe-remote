<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { X } from 'lucide-vue-next'
const props = withDefaults(defineProps<{ title: string; width?: number; busy?: boolean; panelClass?: string; describedBy?: string }>(), { width: 480 })
const emit = defineEmits<{ close: [] }>()
const panel = ref<HTMLElement>()
let prior: HTMLElement | null
function close() { if (!props.busy) emit('close') }
function key(e: KeyboardEvent) {
  if (e.isComposing || e.keyCode === 229 || (e.key !== 'Tab' && e.key !== 'Escape')) return
  const dialogs = document.querySelectorAll('[role="dialog"]')
  if (!panel.value || dialogs[dialogs.length - 1] !== panel.value) return
  if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); return }
  const selector = 'a[href],summary,button,input,textarea,select,[tabindex]:not([tabindex="-1"])'
  const focusable = Array.from(panel.value.querySelectorAll<HTMLElement>(selector)).filter(el =>
    el.tabIndex >= 0 && !el.matches(':disabled') && !el.closest('[inert]') && el.offsetWidth && getComputedStyle(el).visibility === 'visible')
  const active = document.activeElement
  if (!focusable.length || !panel.value.contains(active) || active === panel.value ||
    active === (e.shiftKey ? focusable[0] : focusable.at(-1))) {
    e.preventDefault()
    const target = (e.shiftKey ? focusable.at(-1) : focusable[0]) || panel.value
    target.focus()
  }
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
      <section class="dialog" ref="panel" role="dialog" aria-modal="true" :aria-label="title" :aria-describedby="describedBy" tabindex="-1" :style="{ width: width + 'px' }">
        <header class="dialog-head"><slot name="heading"><h2>{{ title }}</h2></slot><button class="icon" aria-label="关闭" :disabled="busy" @click="close"><X /></button></header>
        <div class="dialog-body"><slot /></div>
        <footer v-if="$slots.actions" class="dialog-foot"><slot name="actions" /></footer>
      </section>
    </div>
  </Teleport>
</template>
