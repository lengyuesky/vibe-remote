<script setup lang="ts">
import { ref } from 'vue'
import { Bell, LoaderCircle, LogOut, Monitor, Moon, Sun } from 'lucide-vue-next'
import { logout, push, state } from '../bridge'
import { show, view } from '../bench'
import { mobile, prefs, alertUser, report, touch } from '../ui'
import Modal from './Modal.vue'
import AccountSettings from './AccountSettings.vue'
import UpdatePanel from './UpdatePanel.vue'
const pushKinds = ref([...state.pushKinds])
const pending = ref(false)
const appearance = [{ id: 'system', title: '跟随系统', icon: Monitor }, { id: 'light', title: '浅色', icon: Sun }, { id: 'dark', title: '深色', icon: Moon }]
const kinds = { approval: '等待审批', question: '等待回答', complete: '任务完成', error: '任务失败', offline: '主机离线' }
async function saveNotifications() {
  pending.value = true
  try {
    await push(pushKinds.value)
    alertUser(pushKinds.value.length ? '已更新通知订阅' : '已关闭推送')
  } catch (err) { report(err) }
  finally { pending.value = false }
}
function signOut() {
  if (view.tabs.some(t => t.dirty) && !confirm('退出后将丢失编辑器中未保存的更改，继续退出？')) return
  logout().catch(report)
}
</script>
<template>
  <Modal title="偏好设置" :width="520" @close="show('')">
    <div class="stack">
      <strong>外观</strong>
      <div class="switches">
        <button v-for="a of appearance" :key="a.id" :class="{ active: prefs.theme === a.id }" @click="prefs.theme = a.id"><component :is="a.icon" />{{ a.title }}</button>
      </div>
      <div class="form-grid">
        <label class="field" v-if="!mobile">界面缩放
          <select v-model.number="prefs.zoom" class="control"><option v-for="n in [85,90,95,100,110,120,130]" :value="n" :key="n">{{ n }}%</option></select>
        </label>
        <label class="field">界面字体<select v-model="prefs.family" class="control"><option value="system">Geist · 系统默认</option><option value="mono">等宽字体</option></select></label>
        <label class="field">正文字号 {{ prefs.text }} px<input type="range" min="12" max="22" v-model.number="prefs.text" /></label>
        <label class="field">终端字号 {{ prefs.terminal }} px<input type="range" min="10" max="24" v-model.number="prefs.terminal" /></label>
      </div>
      <label class="field">终端字体<input class="control" v-model="prefs.terminalFamily" placeholder="系统等宽字体" /></label>
      <label class="check" v-if="!mobile"><input type="checkbox" v-model="prefs.sendWithEnter" />{{ touch ? '外接键盘 ' : '' }}Enter 发送消息，Shift + Enter 换行</label>
      <template v-if="(state.username || state.admin) && state.twoFactor !== undefined">
        <hr class="line" />
        <AccountSettings />
      </template>
      <hr class="line" />
      <strong class="row"><Bell />通知</strong>
      <p class="small muted">通知只显示通用提醒。点击通知后，工作台会同步最新动态。</p>
      <template v-if="state.pushSupported">
        <div class="kinds"><label class="check" v-for="(label, key) in kinds" :key="key"><input type="checkbox" v-model="pushKinds" :value="key" />{{ label }}</label></div>
        <div class="row spread"><button class="btn ghost small" @click="pushKinds = []">清空选择</button><button class="btn small" :disabled="pending || !state.connected" @click="saveNotifications"><LoaderCircle v-if="pending" class="spin" />保存通知设置</button></div>
      </template>
      <p v-else class="note warning">当前环境未启用 Web Push。请使用 HTTPS。iPhone 需从主屏幕打开已添加的 Web App。</p>
      <hr class="line" />
      <UpdatePanel v-if="state.admin" :version="state.version" />
      <span class="muted" v-else>服务端 {{ state.version }}</span>
    </div>
    <template #actions>
      <button class="btn ghost" :disabled="!state.connected" @click="signOut"><LogOut />退出登录</button><span class="grow" />
      <button class="btn primary" @click="show('')">完成</button>
    </template>
  </Modal>
</template>
<style scoped>.kinds { display: flex; flex-wrap: wrap; gap: 7px 18px; }</style>
