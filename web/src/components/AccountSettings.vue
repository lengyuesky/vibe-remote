<script setup lang="ts">
import { ref } from 'vue'
import { LoaderCircle, ShieldCheck, UserPlus } from 'lucide-vue-next'
import { createUser, state } from '../bridge'
import { alertUser, errorText, showTwoFactor } from '../ui'
import Modal from './Modal.vue'
import UsernameField from './UsernameField.vue'

const creating = ref(false)
const username = ref('')
const password = ref('')
const busy = ref(false)
const error = ref('')
function close() {
  creating.value = false
  username.value = password.value = error.value = ''
}
async function create() {
  if (busy.value || !state.connected || !state.admin) return
  busy.value = true
  error.value = ''
  try {
    await createUser(username.value, password.value)
    alertUser('账号已创建。新浏览器登录后，请到设备管理核对指纹并授权。')
    close()
  } catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
</script>

<template>
  <div v-if="state.username" class="row spread wrap">
    <strong class="account">当前账号 · {{ state.username }} <span v-if="state.adminAccount" class="chip">管理员</span></strong>
    <button v-if="state.admin" class="btn small" :disabled="!state.connected" @click="creating = true"><UserPlus />创建账号</button>
  </div>
  <div class="row spread wrap">
    <strong class="row"><ShieldCheck />双重验证 <span class="chip" :class="{ success: state.twoFactor }">{{ state.twoFactor ? '已开启' : '未开启' }}</span></strong>
    <button class="btn small" :disabled="state.phase !== 'pending' && !state.connected" @click="showTwoFactor = true">{{ !state.twoFactor ? '开启双重验证' : state.adminAccount ? '更换验证器' : '关闭双重验证' }}</button>
  </div>
  <p v-if="state.adminAccount" class="small muted">管理员必须开启双重验证。在新设备上使用密码和动态验证码或一次性恢复码登录，即可管理所有主机。</p>
  <p v-else class="small muted">开启后，登录此账号还需提供动态验证码或一次性恢复码。</p>
  <Modal v-if="creating" title="创建账号" :busy="busy" @close="close">
    <form id="create-user" class="stack" @submit.prevent="create">
      <p>普通账号需使用独立的浏览器配置登录。新浏览器需经管理员授权才能访问主机。</p>
      <UsernameField v-model="username" :disabled="busy" autofocus />
      <label class="field">登录密码
        <input v-model="password" class="control" type="password" autocomplete="new-password" required minlength="10" placeholder="至少 10 个字符" :disabled="busy" />
      </label>
      <p v-if="error" class="note error" role="alert">{{ error }}</p>
    </form>
    <template #actions>
      <button class="btn ghost" :disabled="busy" @click="close">取消</button>
      <button type="submit" form="create-user" class="btn primary" :disabled="busy || !state.connected"><LoaderCircle v-if="busy" class="spin" />确认创建</button>
    </template>
  </Modal>
</template>
<style scoped>
.account { overflow-wrap: anywhere; }
</style>
