<script setup lang="ts">
import { ref } from 'vue'
import { Globe, KeyRound, ShieldCheck, UserRoundPen } from 'lucide-vue-next'
import { logoutDevice, state } from '../bridge'
import { confirmDialog } from '../dialog'
import { alertUser, date, report, showTwoFactor } from '../ui'
import AccountPassword from './AccountPassword.vue'

const changing = ref<'change' | 'rename'>()
const busy = ref(false)
async function signOut(id: string, name: string) {
  if (busy.value || !state.connected) return
  if (!await confirmDialog('让「' + name + '」退出登录？已授予的主机权限会保留。',
    { title: '退出此设备', confirmText: '退出登录', danger: true })) return
  busy.value = true
  try {
    await logoutDevice(id)
    alertUser('设备已退出登录')
  } catch (err) { report(err) }
  finally { busy.value = false }
}
</script>

<template>
  <div class="stack account">
    <div v-if="state.username" class="row spread wrap">
      <strong>当前账号 · {{ state.username }} <span v-if="state.adminAccount" class="chip">管理员</span></strong>
      <div v-if="state.phase === 'ready' && state.accountId" class="row wrap">
        <button class="btn small" :disabled="!state.connected" @click="changing = 'rename'"><UserRoundPen />修改用户名</button>
        <button class="btn small" :disabled="!state.connected" @click="changing = 'change'"><KeyRound />修改密码</button>
      </div>
    </div>
    <div class="row spread wrap">
      <strong class="row"><ShieldCheck />双重验证 <span class="chip" :class="{ success: state.twoFactor }">{{ state.twoFactor ? '已开启' : '未开启' }}</span></strong>
      <button class="btn small" :disabled="state.phase !== 'pending' && !state.connected" @click="showTwoFactor = true">{{ !state.twoFactor ? '开启双重验证' : state.adminAccount ? '更换验证器' : '关闭双重验证' }}</button>
    </div>
    <p v-if="state.adminAccount" class="small muted">管理员必须开启双重验证。在新设备上使用密码和动态验证码或一次性恢复码登录，即可管理所有主机。</p>
    <p v-else class="small muted">开启后，登录此账号还需提供动态验证码或一次性恢复码。</p>
    <template v-if="state.phase === 'ready' && state.loginDevices.length">
      <hr class="line" />
      <strong>登录设备</strong>
      <div class="box">
        <div class="device row wrap" v-for="d in state.loginDevices" :key="d.id">
          <Globe class="muted" />
          <div class="grow">
            <strong>{{ d.name }}</strong>
            <p class="small muted">{{ d.loggedIn ? '登录有效期至 ' + date(d.expires) : '已退出' }}</p>
          </div>
          <span v-if="d.current" class="chip">当前设备</span>
          <button v-else-if="d.loggedIn" class="btn small danger" :disabled="busy || !state.connected" @click="signOut(d.id, d.name)">退出此设备</button>
        </div>
      </div>
    </template>
    <AccountPassword v-if="changing" :mode="changing" @close="changing = undefined" />
  </div>
</template>

<style scoped>
.account { overflow-wrap: anywhere; }
.device + .device { margin-top: 12px; padding-top: 12px; border-top: 1px solid var(--border); }
.device .grow { flex-basis: 110px; }
</style>
