<script setup lang="ts">
import { ref, computed, nextTick, watch } from 'vue'
import { AlertCircle, ArrowRight, Copy, Eye, EyeOff, Fingerprint, LoaderCircle, LockKeyhole, RefreshCw, ShieldCheck } from 'lucide-vue-next'
import { login, logout, refresh, setup, state, TwoFactorRequired } from './bridge'
import { copyText, errorText } from './ui'
import AuthArt from './components/AuthArt.vue'
import AccountSettings from './components/AccountSettings.vue'
import UsernameField from './components/UsernameField.vue'
import VerificationCode from './components/VerificationCode.vue'

const location = window.location
const platform = /iPhone|iPad|Android|Windows|Macintosh|Linux/.exec(navigator.userAgent)?.[0] || 'Web'
const browser = /Firefox|Edg|Chrome|Safari/.exec(navigator.userAgent)?.[0] || '浏览器'
const name = ref(platform + ' · ' + (browser === 'Edg' ? 'Edge' : browser))
const username = ref('admin')
const prompted = ref(false)
const password = ref('')
const code = ref('')
const token = ref('')
const visible = ref(false)
const busy = ref(false)
const error = ref('')
const creating = computed(() => state.phase === 'setup')
const pending = computed(() => state.phase === 'pending')
// 旧服务端在匿名状态中直接返回站点的双重验证开关。
const needsCode = computed(() => state.phase === 'login' && (state.twoFactor ?? prompted.value))
watch([username, password, () => state.phase], () => {
  prompted.value = false
  code.value = error.value = ''
})
const title = computed(() => ({ setup: '创建管理员账号', login: '登录工作台', pending: '核对浏览器身份', loading: '正在连接服务端…', ready: '打开工作台' })[state.phase])
async function run(fn: () => Promise<void>) {
  busy.value = true
  error.value = ''
  try { await fn(); password.value = ''; token.value = '' }
  catch (err) {
    if (err instanceof TwoFactorRequired) {
      prompted.value = true
      nextTick(() => document.getElementById('verification-code')?.focus())
    } else error.value = errorText(err)
  }
  finally { code.value = ''; busy.value = false }
}
function submit() {
  if (busy.value || !name.value.trim()) return
  run(() => creating.value
    ? setup(password.value, name.value.trim(), state.setupToken || token.value.trim(), username.value)
    : login(password.value, name.value.trim(), needsCode.value ? code.value.trim() : undefined, username.value))
}
</script>

<template>
  <main class="gate">
    <section class="art">
      <AuthArt />
      <div class="wordmark row"><img alt="" src="/icon-192.png" /> Vibe Remote</div>
      <div class="signature row"><LockKeyhole /> 端到端加密 · 个人远程开发工作台</div>
    </section>
    <section class="panel">
      <div class="login stack">
        <div class="heading">
          <h1>{{ title }}</h1>
          <p v-if="creating">使用服务端提供的一次性凭据完成初始化。当前浏览器将成为第一个可信设备。</p>
          <p v-else-if="state.phase === 'login'">新浏览器登录后需要管理员授权。不同账号请使用独立的浏览器配置。</p>
          <p v-else-if="pending">请管理员在「设备管理」中核对账号和下方指纹，再授权访问主机。</p>
        </div>
        <form v-if="creating || state.phase === 'login'" class="stack" @submit.prevent="submit">
          <label v-if="creating && !state.setupToken" class="field">一次性初始化凭据
            <input v-model="token" class="control" type="password" autocomplete="off" required placeholder="从服务端控制台复制" />
          </label>
          <UsernameField v-if="state.twoFactor === undefined" v-model="username" :disabled="busy" />
          <label class="field">浏览器名称
            <input v-model="name" class="control" required maxlength="60" placeholder="例如，个人 Mac" autocomplete="off" />
          </label>
          <label class="field">{{ creating ? '管理员密码' : '登录密码' }}
            <span class="password"><input v-model="password" class="control" :disabled="busy" :type="visible ? 'text' : 'password'" required :minlength="creating ? 10 : 1" :placeholder="creating ? '至少 10 个字符' : '输入登录密码'" :autocomplete="creating ? 'new-password' : 'current-password'" />
              <button class="icon" type="button" :aria-label="visible ? '隐藏密码' : '显示密码'" @click="visible = !visible"><EyeOff v-if="visible" /><Eye v-else /></button>
            </span>
          </label>
          <VerificationCode v-if="needsCode" v-model="code" :disabled="busy" allow-recovery />
          <button class="btn primary submit" :disabled="busy || !name.trim()" type="submit">
            <LoaderCircle v-if="busy" class="spin" /> {{ creating ? '创建并进入工作台' : '登录' }} <ArrowRight v-if="!busy" />
          </button>
        </form>
        <div v-else-if="pending" class="stack">
          <div class="row fingerprint box"><Fingerprint /><code class="grow">{{ state.fingerprint }}</code><button class="icon" title="复制指纹" @click="copyText(state.fingerprint)"><Copy /></button></div>
          <div class="note"><ShieldCheck /><span>如需在已绑定的主机上恢复访问，在主机终端执行 <code>vibe-client approve {{ state.id }}</code></span></div>
          <button class="btn primary" :disabled="busy" @click="run(refresh)"><RefreshCw :class="{ spin: busy }" />检查授权状态</button>
          <AccountSettings v-if="state.username" />
          <button class="btn ghost" :disabled="busy" @click="run(logout)">返回登录</button>
        </div>
        <button v-else-if="state.error" class="btn" @click="location.reload()"><RefreshCw /> 重新连接</button>
        <LoaderCircle v-else class="spin muted" />
        <div v-if="error || state.error" class="note error" role="alert"><AlertCircle />{{ error || state.error }}</div>
      </div>
      <div class="origin row"><span class="ellipsis">{{ location.host }}</span><span v-if="state.version">v{{ state.version }}</span></div>
    </section>
  </main>
</template>

<style scoped>
.gate { height: 100%; display: grid; grid-template-columns: minmax(0, 1.02fr) minmax(490px, 1fr); overflow: auto; background: var(--surface); }
.art { position: relative; display: flex; flex-direction: column; justify-content: space-between; padding: clamp(28px, 4.5vw, 84px); color: #f2f8ff; min-height: 100%; overflow: hidden; }
.wordmark { position: relative; font-size: 24px; font-weight: 600; letter-spacing: -1px; gap: 11px; }
.wordmark img { width: 44px; height: 44px; border-radius: 13px; border: 1px solid #93c4ec30; }
.signature { position: relative; color: #a1bbd5; font-size: 13px; }
.panel { display: flex; flex-direction: column; min-width: 0; position: relative; padding: 65px 38px 22px; }
.login { width: min(100%, 365px); margin: auto; gap: 28px; }
h1 { font-size: 27px; letter-spacing: -.4px; }
p { font-size: 14px; color: var(--muted); margin-top: 9px; line-height: 1.8; }
form { gap: 18px; }
form :deep(.control) { min-height: 44px; border-radius: 9px; padding: 9px 13px; font-size: 14px; }
.password { position: relative; }
.password input { padding-right: 46px; }
.password button { position: absolute; right: 7px; top: 50%; transform: translateY(-50%); }
.submit { min-height: 45px; border-radius: 9px; font-size: 14px; margin-top: 6px; }
.fingerprint { padding: 18px 13px; overflow-wrap: anywhere; color: var(--accent); }
.origin { margin-top: 27px; justify-content: center; color: var(--subtle); font-size: 12px; }
@media (max-width: 760px) {
  .gate { display: flex; flex-direction: column; }
  .art { min-height: 116px; height: 22%; flex: none; padding: max(20px, env(safe-area-inset-top)) 26px 20px; justify-content: flex-start; }
  .wordmark { font-size: 21px; gap: 8px; }
  .wordmark img { width: 34px; height: 34px; border-radius: 10px; }
  .signature { display: none; }
  .panel { padding: 33px 24px max(18px, env(safe-area-inset-bottom)); flex: 1; }
  .login { margin-top: 0; }
  form :deep(.control) { font-size: 16px; }
  h1 { font-size: 23px; }
}
</style>
