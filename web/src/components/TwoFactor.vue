<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue'
import { Copy, LoaderCircle, ShieldCheck } from 'lucide-vue-next'
import { QrcodeSvg } from 'qrcode.vue'
import { disableTwoFactor, enableTwoFactor, startTwoFactor, state } from '../bridge'
import { alertUser, copyText, errorText } from '../ui'
import Modal from './Modal.vue'
import VerificationCode from './VerificationCode.vue'

const titles = { start: '开启双重验证', bind: '绑定验证器', codes: '保存一次性恢复码', disable: '关闭双重验证' }
const step = ref<keyof typeof titles>()
const password = ref('')
const code = ref('')
const binding = ref<Awaited<ReturnType<typeof startTwoFactor>>>()
const recoveryCodes = ref<string[]>([])
const busy = ref(false)
const error = ref('')

function close() {
  password.value = code.value = error.value = ''
  binding.value = step.value = undefined
  recoveryCodes.value = []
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
  if (busy.value || !state.connected) return
  busy.value = true
  error.value = ''
  try {
    if (step.value === 'start') {
      binding.value = await startTwoFactor(password.value)
      step.value = 'bind'
    } else if (step.value === 'bind') {
      recoveryCodes.value = await enableTwoFactor(code.value.trim())
      binding.value = undefined
      step.value = 'codes'
    } else if (step.value === 'disable') {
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
</script>

<template>
  <div class="stack security">
    <div class="row spread wrap">
      <strong class="row"><ShieldCheck />双重验证 <span class="chip" :class="{ success: state.twoFactor }">{{ state.twoFactor ? '已开启' : '未开启' }}</span></strong>
      <button class="btn small" :disabled="!state.connected" @click="step = state.twoFactor ? 'disable' : 'start'">{{ state.twoFactor ? '关闭双重验证' : '开启双重验证' }}</button>
    </div>
    <p class="small muted">开启后，所有浏览器登录时都需要提供管理员密码和验证器生成的动态验证码。</p>
  </div>
  <Modal v-if="step" :title="titles[step]" :busy="busy || step === 'codes'" @close="close">
    <div v-if="step === 'codes'" class="stack">
      <p class="row success"><ShieldCheck />双重验证已开启</p>
      <p>无法使用验证器时，可用恢复码代替动态验证码。每枚只能使用一次。</p>
      <p class="note warning">恢复码仅显示这一次。请保存在密码管理器或其他安全位置。</p>
      <div class="codes box"><code v-for="item in recoveryCodes" :key="item">{{ item }}</code></div>
      <button class="btn" @click="copyText(recoveryCodes.join('\n'))"><Copy />复制全部恢复码</button>
    </div>
    <form v-else id="two-factor" class="stack" @submit.prevent="submit">
      <template v-if="step === 'bind' && binding">
        <p>用验证器应用扫描二维码，或手动输入下方密钥。请在 5 分钟内完成绑定。</p>
        <div id="two-factor-qr" role="img" aria-label="验证器绑定二维码">
          <QrcodeSvg class="qr" :value="binding.uri" :size="200" level="M" :margin="4" />
        </div>
        <div class="row box secret">
          <code class="grow">{{ binding.secret }}</code>
          <button class="icon" type="button" aria-label="复制绑定密钥" title="复制绑定密钥" @click="copyText(binding.secret)"><Copy /></button>
        </div>
      </template>
      <template v-else>
        <p v-if="step === 'start'">先验证管理员密码，再使用支持 TOTP 的验证器应用绑定账号。</p>
        <p v-else class="note warning">关闭后，所有浏览器登录时将无需动态验证码，已有恢复码也会失效。</p>
        <label class="field">管理员密码
          <input class="control" type="password" v-model="password" autocomplete="current-password" required autofocus :disabled="busy" />
        </label>
      </template>
      <VerificationCode v-if="step !== 'start'" v-model="code" :allow-recovery="step === 'disable'" :disabled="busy" />
      <p class="small muted">{{ step === 'disable' ? '关闭' : '开启' }}双重验证后，其他浏览器将退出登录。</p>
      <p v-if="error" class="note error" role="alert">{{ error }}</p>
    </form>
    <template #actions>
      <button v-if="step === 'codes'" class="btn primary" @click="close">我已保存恢复码</button>
      <template v-else>
        <button class="btn ghost" :disabled="busy" @click="close">取消</button>
        <button type="submit" form="two-factor" class="btn" :class="step === 'disable' ? 'danger' : 'primary'" :disabled="busy || !state.connected">
          <LoaderCircle v-if="busy" class="spin" />{{ step === 'start' ? '下一步' : step === 'bind' ? '确认开启' : '确认关闭' }}
        </button>
      </template>
    </template>
  </Modal>
</template>
<style scoped>
.security { gap: 9px; }
#two-factor-qr { align-self: center; max-width: 100%; }
.qr { display: block; max-width: 100%; height: auto; border-radius: 8px; }
.secret { padding: 8px 12px; }
.secret code, .codes { overflow-wrap: anywhere; user-select: all; }
.codes { display: grid; justify-items: center; gap: 6px; padding: 12px 6px; }
</style>
