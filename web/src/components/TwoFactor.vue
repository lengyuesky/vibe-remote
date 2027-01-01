<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { Copy, LoaderCircle, ShieldCheck } from 'lucide-vue-next'
import { QrcodeSvg } from 'qrcode.vue'
import { disableTwoFactor, enableTwoFactor, finishTwoFactor, startReplacement, startTwoFactor, state } from '../bridge'
import { alertUser, copyText, errorText, showTwoFactor } from '../ui'
import Modal from './Modal.vue'
import VerificationCode from './VerificationCode.vue'

const replacing = state.adminAccount && state.twoFactor
const titles = { start: '开启双重验证', replace: '更换验证器', bind: replacing ? '绑定新验证器' : '绑定验证器', codes: '保存一次性恢复码', disable: '关闭双重验证' }
const step = ref<keyof typeof titles>(replacing ? 'replace' : state.twoFactor ? 'disable' : 'start')
const available = computed(() => state.phase === 'pending' || state.phase === 'twoFactorSetup' || state.connected)
const action = computed(() => step.value === 'disable' ? '确认关闭' : step.value !== 'bind' ? '下一步' : replacing ? '确认更换' : '确认开启')
const password = ref('')
const code = ref('')
const binding = ref<Awaited<ReturnType<typeof startTwoFactor>>>()
const recoveryCodes = ref<string[]>([])
const busy = ref(false)
const error = ref('')

// 改名后服务端会作废尚未确认的二维码。已经生成的恢复码仍须留给用户保存。
let bindingUser = ''
watch([() => state.username, step, busy], ([name, current, pending]) => {
  if (pending || current !== 'bind' || name === bindingUser) return
  binding.value = undefined
  password.value = code.value = ''
  step.value = replacing ? 'replace' : 'start'
  error.value = '用户名已更改，请重新开始绑定。'
})

function close() {
  password.value = code.value = error.value = ''
  binding.value = undefined
  recoveryCodes.value = []
  showTwoFactor.value = false
}
function warnBeforeLeaving(e: BeforeUnloadEvent) {
  if (step.value === 'codes' || (busy.value && step.value === 'bind')) {
    e.preventDefault()
    e.returnValue = ''
  }
}
window.addEventListener('beforeunload', warnBeforeLeaving)
onBeforeUnmount(() => window.removeEventListener('beforeunload', warnBeforeLeaving))

async function submit() {
  if (busy.value || !available.value) return
  busy.value = true
  error.value = ''
  try {
    if (step.value === 'start' || step.value === 'replace') {
      bindingUser = state.username
      binding.value = step.value === 'replace'
        ? await startReplacement(password.value, code.value.trim())
        : await startTwoFactor(password.value)
      step.value = 'bind'
    } else if (step.value === 'bind') {
      recoveryCodes.value = await enableTwoFactor(code.value.trim())
      binding.value = undefined
      step.value = 'codes'
    } else if (step.value === 'disable' && !state.adminAccount) {
      await disableTwoFactor(password.value, code.value.trim())
      close()
      alertUser('双重验证已关闭')
    }
  } catch (err) { error.value = errorText(err) }
  finally {
    password.value = code.value = ''
    busy.value = false
  }
}
async function saved() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await finishTwoFactor()
    close()
  } catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
</script>

<template>
  <Modal :title="titles[step]" :busy="busy || step === 'codes'" @close="close">
    <div v-if="step === 'codes'" class="stack">
      <p class="row success"><ShieldCheck />{{ replacing ? '验证器已更换，原验证器和旧恢复码已失效' : '双重验证已开启' }}</p>
      <p>无法使用验证器时，可用恢复码代替动态验证码。每枚只能使用一次。</p>
      <p class="note warning">恢复码仅显示这一次。请保存在密码管理器或其他安全位置。</p>
      <div class="codes box"><code v-for="item in recoveryCodes" :key="item">{{ item }}</code></div>
      <button class="btn" @click="copyText(recoveryCodes.join('\n'))"><Copy />复制全部恢复码</button>
      <p v-if="error" class="note error" role="alert">{{ error }}</p>
    </div>
    <form v-else id="two-factor" class="stack" @submit.prevent="submit">
      <template v-if="step === 'bind' && binding">
        <p>{{ replacing ? '用新验证器' : '用验证器应用' }}扫描二维码，或手动输入下方密钥。请在 5 分钟内完成绑定。</p>
        <div id="two-factor-qr" role="img" aria-label="验证器绑定二维码">
          <QrcodeSvg class="qr" :value="binding.uri" :size="200" level="M" :margin="4" />
        </div>
        <div class="row box secret">
          <code class="grow">{{ binding.secret }}</code>
          <button class="icon" type="button" aria-label="复制绑定密钥" title="复制绑定密钥" @click="copyText(binding.secret)"><Copy /></button>
        </div>
      </template>
      <template v-else>
        <p v-if="step === 'start'">先验证登录密码，再使用支持 TOTP 的验证器应用绑定当前账号。</p>
        <template v-else-if="step === 'replace'">
          <p>输入登录密码和当前验证器生成的未使用动态码，也可使用一枚新的恢复码。刚用动态码登录时，请等下一组数字。</p>
          <p class="note warning">点击「下一步」会消耗本次验证码或恢复码。确认更换前，原验证器仍然有效。</p>
        </template>
        <p v-else class="note warning">关闭后，登录此账号将无需动态验证码，已有恢复码也会失效。</p>
        <label class="field">登录密码
          <input class="control" type="password" v-model="password" autocomplete="current-password" required autofocus :disabled="busy" />
        </label>
      </template>
      <VerificationCode v-if="step !== 'start'" :key="step" v-model="code" :allow-recovery="step === 'disable' || step === 'replace'" :disabled="busy" />
      <p class="small muted">{{ replacing ? '更换验证器' : step === 'disable' ? '关闭双重验证' : '开启双重验证' }}后，此账号的其他登录会话将失效。</p>
      <p v-if="error" class="note error" role="alert">{{ error }}</p>
    </form>
    <template #actions>
      <button v-if="step === 'codes'" class="btn primary" :disabled="busy" @click="saved"><LoaderCircle v-if="busy" class="spin" />我已保存恢复码</button>
      <template v-else>
        <button class="btn ghost" :disabled="busy" @click="close">取消</button>
        <button type="submit" form="two-factor" class="btn" :class="step === 'disable' ? 'danger' : 'primary'" :disabled="busy || !available">
          <LoaderCircle v-if="busy" class="spin" />{{ action }}
        </button>
      </template>
    </template>
  </Modal>
</template>
<style scoped>
#two-factor-qr { align-self: center; max-width: 100%; }
.qr { display: block; max-width: 100%; height: auto; border-radius: 8px; }
.secret { padding: 8px 12px; }
.secret code, .codes { overflow-wrap: anywhere; user-select: all; }
.codes { display: grid; justify-items: center; gap: 6px; padding: 12px 6px; }
</style>
