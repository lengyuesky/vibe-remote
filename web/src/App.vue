<script setup lang="ts">
import { defineAsyncComponent, onMounted } from 'vue'
import { CircleAlert, CheckCircle2, X } from 'lucide-vue-next'
import { init, onEvent, state } from './bridge'
import { alertUser, errorText, showTwoFactor, toast } from './ui'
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
</script>

<template>
  <Workbench v-if="state.phase === 'ready'" />
  <AuthView v-else />
  <TwoFactor v-if="showTwoFactor" />
  <div v-if="toast" class="notice row" :class="{ fail: toast.error }" role="status">
    <CircleAlert v-if="toast.error" /><CheckCircle2 v-else />
    <span>{{ toast.message }}</span>
    <button class="icon" aria-label="关闭通知" @click="toast = undefined"><X /></button>
  </div>
</template>
<style scoped>
.notice { position: fixed; bottom: max(24px, env(safe-area-inset-bottom)); left: 50%; transform: translateX(-50%); border: 1px solid var(--border); background: var(--elevated); box-shadow: var(--shadow); padding: 7px 7px 7px 14px; border-radius: 10px; max-width: min(92vw, 570px); width: max-content; z-index: 350; overflow-wrap: anywhere; }
html[data-touch] .notice { position: absolute; bottom: max(8px, var(--safe-bottom)); }
.notice > svg { color: var(--success); }
.notice.fail > svg { color: var(--danger); }
.notice span { max-height: calc(var(--app-height) * .28); overflow: auto; }
</style>
