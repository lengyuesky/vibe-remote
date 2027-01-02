<script setup lang="ts">
import { computed, ref } from 'vue'
import { Copy, Download, RefreshCw } from 'lucide-vue-next'
import { autoUpdate, checkUpdate, installUpdate, state } from '../bridge'
import { confirmDialog } from '../dialog'
import { alertUser, copyText, report } from '../ui'
import { online } from '../catalog'
const props = defineProps<{ hostId?: string; version?: string }>()
const busy = ref(false)
const result = ref<Awaited<ReturnType<typeof checkUpdate>>>()
const update = computed(() => result.value || (props.hostId ? null : state.serverUpdate))
const ready = computed(() => state.admin && !busy.value && (props.hostId ? online(props.hostId) : state.connected))
async function run(action: 'install' | 'check' | 'auto') {
  if (!ready.value) return
  busy.value = true
  try {
    if (action === 'install') {
      const version = update.value?.version
      if (!version || !await confirmDialog(`确认安装 ${version} 并重启${props.hostId ? '这台主机的客户端' : '服务端'}？`,
        { title: '安装更新', confirmText: '安装并重启', danger: true })) return
      const accepted = await installUpdate(props.hostId, version)
      if (props.hostId) result.value = undefined
      alertUser(accepted?.note || '已发出安装请求')
    } else {
      if (action === 'auto') await autoUpdate(!update.value?.auto, props.hostId)
      if (props.hostId) result.value = undefined
      result.value = await checkUpdate(props.hostId)
    }
  } catch (err) { report(err) }
  finally { busy.value = false }
}
</script>
<template>
  <div class="stack update">
    <div class="row spread wrap"><strong>{{ hostId ? '客户端更新' : '服务端' }} {{ update?.current || version }}</strong><button class="btn small" :disabled="!ready" @click="run('check')"><RefreshCw :class="{ spin: busy }" />检查更新</button></div>
    <template v-if="update">
      <div class="muted small">{{ update.available ? '发现新版本 ' + update.version : (update.note || '当前已是最新版本') }}</div>
      <p class="small muted" v-if="update.source">更新来源 <a v-if="update.source.startsWith('https://')" :href="update.source" target="_blank" rel="noopener noreferrer">{{ update.source }}</a><template v-else>{{ update.source }}</template></p>
      <p v-if="update.available && update.note">{{ update.note }}</p>
      <div v-if="update.command" class="row box"><code class="grow">{{ update.command }}</code><button class="icon" title="复制命令" @click="copyText(update.command)"><Copy /></button></div>
      <button v-if="update.available && !update.docker && update.installable !== false" class="btn primary" :disabled="!ready" @click="run('install')"><Download />安装并重启</button>
      <label v-if="(hostId || !state.policy) && typeof update.auto === 'boolean'" class="check"><input type="checkbox" :checked="update.auto" :disabled="!ready" @click.prevent="run('auto')" />自动检查新版本</label>
    </template>
  </div>
</template>
<style scoped>.update { gap: 9px; overflow-wrap: anywhere; }</style>
