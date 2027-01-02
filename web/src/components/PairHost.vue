<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { Copy, Fingerprint, Laptop, LoaderCircle, RefreshCw } from 'lucide-vue-next'
import { confirmHost, pair, revoke, state } from '../bridge'
import { confirmDialog } from '../dialog'
import { pendingHosts } from '../catalog'
import { show, switchHost } from '../bench'
import { alertUser, copyText, errorText } from '../ui'
import Modal from './Modal.vue'

const code = ref<Awaited<ReturnType<typeof pair>>>()
const busy = ref(false)
const error = ref('')
const time = ref(Date.now())
const expiresIn = computed(() => Math.max(0, Math.ceil(((code.value?.expires || 0) - time.value) / 1000)))
const timer = window.setInterval(() => { time.value = Date.now() }, 1000)
onUnmounted(() => clearInterval(timer))
async function generate() {
  busy.value = true
  error.value = ''
  try { code.value = await pair() }
  catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
async function handle(id: string, accept: boolean) {
  if (!accept && !await confirmDialog('拒绝这台主机的配对请求？',
    { title: '拒绝主机配对', confirmText: '拒绝', danger: true })) return
  busy.value = true
  error.value = ''
  try {
    if (accept) {
      await confirmHost(id)
      switchHost(id)
      show('')
      alertUser('主机已配对')
    } else {
      await revoke(id)
      show('devices')
    }
  } catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
onMounted(() => { if (!pendingHosts.value.length) generate() })
</script>
<template>
  <Modal :title="pendingHosts.length ? '核对主机指纹' : '添加主机'" :busy="busy" @close="show('')">
    <div v-if="pendingHosts.length" class="stack">
      <p class="note warning"><Fingerprint />请核对接入端显示的主机名称和指纹，确认完全一致后授权。</p>
      <div class="box stack" v-for="h in pendingHosts" :key="h.id">
        <div class="row"><Laptop /><strong class="ellipsis">{{ h.name }}</strong></div>
        <code class="fingerprint">{{ h.fingerprint }}</code>
        <div class="row">
          <button class="btn danger" :disabled="busy" @click="handle(h.id, false)">拒绝</button>
          <button class="btn primary grow" :disabled="busy" @click="handle(h.id, true)">指纹一致，确认配对</button>
        </div>
      </div>
    </div>
    <div v-else-if="code && expiresIn" class="stack">
      <p>复制下方命令，在开发主机的 Vibe Remote 桌面版中粘贴并选择项目目录。使用命令行版时，进入项目目录执行该命令。</p>
      <div class="command row"><code class="grow">{{ code.command }}</code><button title="复制接入命令" aria-label="复制接入命令" class="icon" @click="copyText(code.command)"><Copy /></button></div>
      <div v-if="code.siteFingerprint" class="row spread wrap"><span class="muted">站点指纹</span><code class="fingerprint">{{ code.siteFingerprint }}</code></div>
      <div class="row spread"><span class="muted">一次性配对码</span><strong class="pair mono">{{ code.code }}</strong></div>
      <div class="note"><LoaderCircle class="spin" />等待接入端连接，还剩 {{ expiresIn }} 秒</div>
    </div>
    <div v-else-if="busy" class="empty"><LoaderCircle class="spin" />正在生成配对码…</div>
    <div v-else class="row spread"><span>{{ code ? '配对码已过期' : '无法生成配对码' }}</span><button class="btn" :disabled="!state.connected" @click="generate"><RefreshCw />重新生成</button></div>
    <p class="note error" v-if="error">{{ error }}</p>
  </Modal>
</template>
<style scoped>
.command { padding: 14px; background: var(--bg); border: 1px solid var(--border); border-radius: 8px; }
code { overflow-wrap: anywhere; line-height: 1.75; font-size: 12px; }
.fingerprint { color: var(--accent); }
.pair { font-size: 19px; letter-spacing: .8px; }
.error { margin-top: 14px; }
</style>
