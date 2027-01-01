<script setup lang="ts">
import { computed, ref } from 'vue'
import { LoaderCircle } from 'lucide-vue-next'
import { changePassword, changeUsername, createUser, modifyUser, state, type Account } from '../bridge'
import { alertUser, errorText } from '../ui'
import Modal from './Modal.vue'
import UsernameField from './UsernameField.vue'

const props = defineProps<{ mode: 'create' | 'change' | 'reset' | 'rename'; target?: Account }>()
const emit = defineEmits<{ close: [] }>()
const title = { create: '创建账号', change: '修改密码', reset: '重置密码', rename: '修改用户名' }
const action = { create: '确认创建', change: '确认修改', reset: '确认重置', rename: '确认修改' }
const previous = state.username
const username = ref(props.mode === 'rename' ? previous : '')
const current = ref('')
const password = ref('')
const repeat = ref('')
const error = ref('')
const busy = ref(false)
const stale = computed(() => {
  if (props.mode === 'rename') return previous !== state.username
  if (props.mode === 'reset') return state.accounts.find(a => a.id === props.target?.id)?.username !== props.target?.username
  return false
})
const available = computed(() => {
  if (!state.connected || stale.value) return false
  if (props.mode === 'rename') return !!username.value.trim() && username.value.trim() !== previous
  return props.mode === 'change' || state.admin && (props.mode === 'create' || (props.target && !props.target.admin))
})
async function submit() {
  if (!available.value || busy.value) return
  if ((props.mode === 'change' || props.mode === 'reset') && password.value !== repeat.value) {
    error.value = '两次输入的新密码不一致'
    return
  }
  busy.value = true
  error.value = ''
  try {
    if (props.mode === 'create') {
      await createUser(username.value.trim(), password.value)
      alertUser('账号已创建。新浏览器登录后，请到设备管理核对指纹并授权。')
    } else if (props.mode === 'rename') {
      await changeUsername(current.value, username.value.trim(), previous)
      alertUser('用户名已修改，下次请用新用户名登录')
    } else if (props.mode === 'change') {
      await changePassword(current.value, password.value)
      alertUser('已修改密码，其他设备需要重新登录')
    } else if (props.target) {
      await modifyUser(props.target, 'reset', password.value)
      alertUser('已重置密码，该账号需要重新登录')
    }
    emit('close')
  } catch (err) { error.value = errorText(err) }
  finally {
    current.value = password.value = repeat.value = ''
    busy.value = false
  }
}
</script>

<template>
  <Modal :title="title[mode]" :busy="busy" @close="emit('close')">
    <form id="account-password" class="stack" @submit.prevent="submit">
      <template v-if="mode === 'create'">
        <p>请用独立的浏览器配置登录普通账号。管理员核对指纹并授权后，新浏览器才能访问主机。</p>
        <UsernameField v-model="username" :disabled="busy" autofocus />
      </template>
      <template v-else-if="mode === 'change' || mode === 'rename'">
        <template v-if="mode === 'rename'">
          <p>下次登录请使用新用户名。已登录的设备和主机授权保持不变。<span v-if="state.twoFactor">原验证器仍然有效，应用里可能显示旧用户名。</span></p>
          <UsernameField v-model="username" label="新用户名" :disabled="busy" autofocus />
          <p class="small muted">1～32 个字符，可用汉字、字母、数字、点、下划线和短横线，区分大小写。</p>
        </template>
        <p v-else>修改后仅保留本次登录，双重验证设置保持不变。</p>
        <label class="field">当前密码
          <input v-model="current" class="control" type="password" autocomplete="current-password" required :autofocus="mode === 'change'" :disabled="busy" />
        </label>
      </template>
      <p v-else class="note warning">重置「{{ target?.username }}」的密码后，该账号将退出所有设备，双重验证设置保持不变。</p>
      <label v-if="mode !== 'rename'" class="field">{{ mode === 'create' ? '登录密码' : '新密码' }}
        <input v-model="password" class="control" type="password" autocomplete="new-password" required minlength="10" placeholder="至少 10 个字符" :autofocus="mode === 'reset'" :disabled="busy" />
      </label>
      <label v-if="mode === 'change' || mode === 'reset'" class="field">确认新密码
        <input v-model="repeat" class="control" type="password" autocomplete="new-password" required minlength="10" :disabled="busy" />
      </label>
      <p v-if="stale && !busy" class="note warning" role="alert">用户名已更改，请关闭后重新核对。</p>
      <p v-else-if="error" class="note error" role="alert">{{ error }}</p>
    </form>
    <template #actions>
      <button class="btn ghost" :disabled="busy" @click="emit('close')">取消</button>
      <button type="submit" form="account-password" class="btn primary" :disabled="busy || !available"><LoaderCircle v-if="busy" class="spin" />{{ action[mode] }}</button>
    </template>
  </Modal>
</template>
