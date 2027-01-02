<script setup lang="ts">
import { defineAsyncComponent, onMounted, watch } from 'vue'
import { CircleAlert, CheckCircle2, X } from 'lucide-vue-next'
import { init, onEvent, state } from './bridge'
import { alertUser, dismissToast, errorText, showTwoFactor, toasts } from './ui'
import { cancelDialogs } from './dialog'
import ConfirmDialog from './components/ConfirmDialog.vue'
import AuthView from './AuthView.vue'
const Workbench = defineAsyncComponent(() => import('./Workbench.vue'))
const TwoFactor = defineAsyncComponent(() => import('./components/TwoFactor.vue'))

onEvent((host, event) => {
  if (event.type === 'receipt') {
    const name = state.hosts.find(h => h.id === host)?.name || '接入端'
    alertUser(name + ' · ' + event.message, event.failed)
  }
})
onMounted(() => init().catch(error => { state.error = errorText(error) }))
// 断开授权或切换账号后，旧页面待确认的操作全部取消。
watch([() => state.id, () => state.phase], cancelDialogs)
function hideToast(el: Element) {
  // 淡出期间节点还留在 DOM 中，立即移出键盘导航和读屏通知。
  el.setAttribute('inert', '')
  el.setAttribute('aria-hidden', 'true')
}
</script>

<template>
  <Workbench v-if="state.phase === 'ready'" />
  <AuthView v-else />
  <TwoFactor v-if="showTwoFactor" />
  <ConfirmDialog />
  <TransitionGroup tag="div" name="notice" class="notices" @before-leave="hideToast">
    <div v-for="toast in toasts" :key="toast.id" class="notice row" :class="{ fail: toast.error }"
      :role="toast.error ? 'alert' : 'status'" :aria-live="toast.error ? 'assertive' : 'polite'">
      <CircleAlert v-if="toast.error" /><CheckCircle2 v-else />
      <span>{{ toast.message }}</span>
      <button class="icon" aria-label="关闭通知" @click="dismissToast(toast.id)"><X /></button>
    </div>
  </TransitionGroup>
</template>
<style scoped>
.notices { position: fixed; bottom: max(24px, var(--safe-bottom)); inset-inline: 0; z-index: 350; display: flex; flex-direction: column; align-items: center; gap: 8px; pointer-events: none; }
html[data-touch] .notices { position: absolute; bottom: max(8px, var(--safe-bottom)); }
.notice { border: 1px solid var(--border); background: var(--elevated); box-shadow: var(--shadow); padding: 7px 7px 7px 14px; border-radius: 10px; max-width: min(92%, 570px); width: max-content; overflow-wrap: anywhere; pointer-events: auto; }
.notices:has(> :nth-child(4)) .notice[inert] { display: none; }
.notice > svg { color: var(--success); }
.notice.fail > svg { color: var(--danger); }
.notice span { max-height: calc(var(--app-height) * .2); overflow: auto; }
@media (max-width: 760px) {
  body:has(.confirm-dialog) .notices { top: max(8px, env(safe-area-inset-top)); bottom: auto; }
}
</style>
