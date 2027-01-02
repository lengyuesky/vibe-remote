<script setup lang="ts">
import { computed, ref } from 'vue'
import { ChevronRight, Globe, UserPlus } from 'lucide-vue-next'
import { modifyUser, state, type Account, type Browser } from '../bridge'
import { confirmDialog } from '../dialog'
import { alertUser, date, report } from '../ui'
import AccountPassword from './AccountPassword.vue'

const creating = ref(false)
const resetting = ref<Account>()
const busy = ref(false)
const available = computed(() => state.admin && state.connected && !busy.value)
const devices = computed(() => {
  const groups = new Map<string, Browser[]>()
  for (const device of state.browsers) {
    if (!device.accountId) continue
    if (!groups.has(device.accountId)) groups.set(device.accountId, [])
    groups.get(device.accountId)!.push(device)
  }
  return groups
})
const hostNames = computed(() => new Map(state.hosts.map(h => [h.id, h.name])))
function scope(device: Browser) {
  if (device.status === 'pending') return '等待管理员授权'
  if (device.status === 'unverified') return '等待双重验证'
  if (device.admin) return '所有主机'
  const names = device.hosts.map(id => hostNames.value.get(id) || id).join('、')
  return names ? names + ' · ' + (device.expires ? '授权至 ' + date(device.expires) : '长期有效') : '未授权主机'
}
async function manage(user: Account, op: 'disable' | 'enable' | 'logout') {
  if (user.admin || !available.value) return
  const name = '「' + user.username + '」'
  const message = {
    disable: '停用' + name + '？该账号将退出所有设备，暂停访问已授权的主机。',
    enable: '恢复' + name + '？该账号重新登录后可继续使用未到期的主机授权。',
    logout: '让' + name + '退出所有设备？该账号可以重新登录，已有主机授权会保留。',
  }
  const action = { disable: '停用账号', enable: '恢复账号', logout: '强制退出' }[op]
  if (!await confirmDialog(message[op], { title: action, confirmText: action, danger: op !== 'enable' })) return
  if (!available.value || !state.accounts.some(a => a.id === user.id && a.username === user.username && !a.admin)) return
  busy.value = true
  try {
    await modifyUser(user, op)
    alertUser(name + { disable: '已停用', enable: '已恢复', logout: '已退出所有设备' }[op])
  } catch (err) { report(err) }
  finally { busy.value = false }
}
</script>

<template>
  <section v-if="state.admin" class="stack manage">
    <div class="row spread wrap">
      <strong>账号管理 · {{ state.accounts.length }}</strong>
      <button class="btn small" :disabled="!available" @click="creating = true"><UserPlus />创建账号</button>
    </div>
    <div class="box" v-if="state.accounts.length">
      <details v-for="user in state.accounts" :key="user.id">
        <summary class="row">
          <ChevronRight />
          <div class="grow">
            <div class="row wrap"><strong>{{ user.username }}</strong>
              <span v-if="user.admin" class="chip">管理员</span>
              <span v-else-if="user.disabled" class="danger small">已停用</span>
            </div>
            <span class="muted small">双重验证{{ user.twoFactor ? '已开启' : '未开启' }}</span>
          </div>
          <span class="chip">{{ devices.get(user.id)?.length || 0 }} 台设备</span>
        </summary>
        <div class="stack details">
          <div v-if="!user.admin" class="row wrap">
            <button class="btn small" :disabled="!available" @click="resetting = user">重置密码</button>
            <button v-if="user.disabled" class="btn small" :disabled="!available" @click="manage(user,'enable')">恢复账号</button>
            <template v-else>
              <button class="btn small" :disabled="!available" @click="manage(user,'logout')">强制退出</button>
              <button class="btn small danger" :disabled="!available" @click="manage(user,'disable')">停用账号</button>
            </template>
          </div>
          <div v-for="d of devices.get(user.id)" :key="d.id">
            <div class="row wrap"><Globe />{{ d.name }}<span class="muted small">{{ d.loggedIn ? '已登录' : '已退出' }}</span></div>
            <p class="muted small">{{ user.disabled ? '授权暂停 · ' : '' }}{{ scope(d) }}</p>
            <code class="subtle small">{{ d.fingerprint }}</code>
          </div>
          <span v-if="!devices.has(user.id)" class="muted small">此账号暂无设备</span>
        </div>
      </details>
    </div>
    <AccountPassword v-if="creating" mode="create" @close="creating = false" />
    <AccountPassword v-if="resetting" mode="reset" :target="resetting" @close="resetting = undefined" />
  </section>
</template>

<style scoped>
.manage { overflow-wrap: anywhere; }
.box { padding-block: 0; }
details + details { border-top: 1px solid var(--border); }
summary { cursor: pointer; padding-block: 12px; list-style: none; }
summary::-webkit-details-marker { display: none; }
summary:hover { color: var(--accent); }
details[open] summary > svg { transform: rotate(90deg); }
.details { padding-bottom: 14px; gap: 10px; }
</style>
