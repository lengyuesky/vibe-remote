<script setup lang="ts">
import { ref } from 'vue'
import { ExternalLink, RefreshCw } from 'lucide-vue-next'
import { refresh, rpc, state } from '../bridge'
import { hosts } from '../catalog'
import { date, errorText } from '../ui'
import UpdatePanel from './UpdatePanel.vue'

defineProps<{ section: 'advanced' | 'about' }>()
const origin = location.origin
const busy = ref(false)
const result = ref('')
const errors = ref<Record<string, string>>({})
async function diagnose() {
  busy.value = true
  errors.value = {}
  result.value = ''
  try {
    const start = performance.now()
    await refresh()
    result.value = '服务端响应 ' + Math.round(performance.now() - start) + ' ms'
    await Promise.all(hosts.value.filter(h => h.ready).map(async host => {
      const start = performance.now()
      try {
        await rpc(host.id, 'host.ping')
        const current = hosts.value.find(h => h.id === host.id)
        if (current?.ready) current.latency = Math.round(performance.now() - start)
      } catch (err) { errors.value[host.id] = errorText(err) }
    }))
  } catch (err) { result.value = '服务端无响应 · ' + errorText(err) }
  finally { busy.value = false }
}
</script>

<template>
  <section v-if="section === 'advanced'" class="stack">
    <div class="row spread wrap">
      <strong class="row"><i class="dot" :class="{ online: state.connected }" />{{ state.connected ? '服务端已连接' : '服务端离线' }}</strong>
      <button class="btn small" :disabled="busy" @click="diagnose"><RefreshCw :class="{ spin: busy }" />连接诊断</button>
    </div>
    <div class="box stack info">
      <p>站点 · {{ origin }}</p><p>服务端 · {{ state.version }}</p>
      <p>当前浏览器指纹 · <code>{{ state.fingerprint }}</code></p>
      <p v-if="state.offlineAt">上次同步 · {{ date(state.offlineAt) }}</p>
      <p v-if="result" role="status">{{ result }}</p>
    </div>
    <strong>主机连接 · {{ hosts.length }}</strong>
    <div class="box info" v-for="host of hosts" :key="host.id">
      <div class="row spread"><strong>{{ host.name }}</strong><span class="chip">{{ host.version }}</span></div>
      <p class="muted">{{ errors[host.id] || host.error || (host.upgradeRequired ? '等待接入端升级' : host.ready ? '已连接 · ' + (host.latency == null ? '等待测速' : host.latency + ' ms') : host.online ? '握手中' : '离线') }}</p>
    </div>
    <p class="muted small">诊断会刷新站点状态，并向已连接的主机发送延迟测试请求。</p>
  </section>
  <section v-else class="stack">
    <div class="row brand"><img src="/icon-192.png" width="46" height="46" alt="" />
      <div><strong>Vibe Remote</strong><p class="muted small">远程开发工作台</p></div>
    </div>
    <UpdatePanel v-if="state.admin" :version="state.version" />
    <p v-else>服务端 {{ state.version }}</p>
    <a class="row" href="https://github.com/lengyuesky/vibe-remote" target="_blank" rel="noopener noreferrer">在 GitHub 查看项目 <ExternalLink /></a>
  </section>
</template>
<style scoped>
.info { overflow-wrap: anywhere; }
.brand { gap: 14px; }
.brand strong { font-size: 19px; }
</style>
