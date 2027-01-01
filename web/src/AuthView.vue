<script setup lang="ts">
import { ref, computed, nextTick, watch } from 'vue'
import { AlertCircle, ArrowRight, Copy, Eye, EyeOff, Fingerprint, LoaderCircle, RefreshCw, ShieldCheck } from 'lucide-vue-next'
import { login, logout, refresh, setup, state, TwoFactorRequired } from './bridge'
import { copyText, errorText, showTwoFactor } from './ui'
import AuthArt from './components/AuthArt.vue'
import AccountSettings from './components/AccountSettings.vue'
import UsernameField from './components/UsernameField.vue'
import VerificationCode from './components/VerificationCode.vue'

watch(() => state.site.name, name => { document.title = name }, { immediate: true })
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
const binding = computed(() => state.phase === 'twoFactorSetup')
// 旧服务端在匿名状态中直接返回站点的双重验证开关。
const needsCode = computed(() => state.phase === 'login' && (state.twoFactor ?? prompted.value))
watch([username, password, () => state.phase], () => {
  prompted.value = false
  code.value = error.value = ''
})
const title = computed(() => ({
  setup: '创建管理员账号', login: '登录工作台', pending: '核对浏览器身份',
  twoFactorSetup: '绑定管理员验证器', loading: '正在连接服务端…', ready: '打开工作台',
})[state.phase])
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
    <AuthArt />
    <section class="panel">
      <div class="login stack">
        <div class="heading">
          <h1>{{ title }}</h1>
          <p v-if="state.phase === 'login' && state.site.welcome" class="welcome">{{ state.site.welcome }}</p>
          <p v-if="state.phase === 'login' && state.site.announcement" class="welcome note">{{ state.site.announcement }}</p>
          <p v-if="creating">使用服务端的一次性凭据创建账号，然后绑定验证器。</p>
          <p v-else-if="binding">为管理员账号开启双重验证后，即可进入工作台。</p>
          <p v-else-if="state.phase === 'login'">管理员需双重验证，普通账号首次在此浏览器登录需授权。不同账号请使用独立的浏览器配置。</p>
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
            <LoaderCircle v-if="busy" class="spin" /> {{ creating ? '创建并绑定验证器' : '登录' }} <ArrowRight v-if="!busy" />
          </button>
        </form>
        <div v-else-if="binding" class="stack">
          <strong class="account">当前账号 · {{ state.username }}</strong>
          <button class="btn primary submit" :disabled="busy" @click="showTwoFactor = true"><ShieldCheck />开启双重验证</button>
          <button class="btn ghost" :disabled="busy" @click="run(logout)">退出登录</button>
        </div>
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
.gate {
  height: 100%;
  display: grid;
  grid-template-columns: minmax(0, .96fr) minmax(480px, 1.04fr);
  overflow: auto;
  background: var(--surface);
}
.panel { display: flex; flex-direction: column; min-width: 0; padding: 56px 40px 26px; }
.welcome { white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text); }
.welcome.note { display: block; max-height: 8em; overflow: auto; }
.login { width: min(100%, 372px); margin: auto; gap: 26px; }
h1 { font-size: 28px; font-weight: 620; line-height: 1.35; letter-spacing: -.5px; }
p { font-size: 14px; color: var(--muted); margin-top: 10px; line-height: 1.75; }
form { gap: 17px; }
form :deep(.field) { gap: 7px; font-size: 13px; }
form :deep(.control) { min-height: 45px; border-radius: 10px; padding: 9px 13px; font-size: 14px; }
.password { position: relative; }
.password input { padding-right: 48px; }
.password button { position: absolute; right: 5px; inset-block: 0; margin-block: auto; }
.submit { min-height: 46px; border-radius: 10px; font-size: 14px; margin-top: 6px; gap: 10px; }
.fingerprint { padding: 18px 13px; overflow-wrap: anywhere; color: var(--accent); }
.account { overflow-wrap: anywhere; }
.origin { margin-top: 28px; justify-content: center; color: var(--subtle); font-size: 12px; }
.origin span + span { padding-left: 10px; border-left: 1px solid var(--border); flex: none; }
@media (max-width: 850px) {
  .gate { display: flex; flex-direction: column; }
  .panel { padding: clamp(25px, 5dvh, 46px) 7vw max(18px, env(safe-area-inset-bottom)); flex: 1; }
  .login { margin-top: 0; gap: 20px; }
  form :deep(.control) { font-size: 16px; }
  h1 { font-size: 24px; }
}
@media (max-height: 600px) {
  .panel { padding-block: 20px; }
  form, .login { gap: 13px; }
}
</style>
