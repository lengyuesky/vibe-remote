<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { LoaderCircle, RotateCcw } from 'lucide-vue-next'
import { savePolicy, state, type Policy } from '../bridge'
import { confirmDialog } from '../dialog'
import { alertUser, errorText } from '../ui'
import AccountManager from './AccountManager.vue'

const defaults: Policy = {
  name: 'Vibe Remote', welcome: '', announcement: '', loginDays: 30, pairMinutes: 5,
  pendingHours: 24, grantHours: 0, allowPermanent: true, autoCheck: false,
}
const keys = Object.keys(defaults) as (keyof Policy)[]
const base = ref<Policy>({ ...defaults })
const draft = ref<Policy>({ ...defaults })
const busy = ref(false)
const error = ref('')
const dirty = computed(() => keys.some(k => draft.value[k] !== base.value[k]))
const stale = computed(() => state.policy && keys.some(k => base.value[k] !== state.policy![k]))
const available = computed(() => state.connected && state.admin && !busy.value)
defineExpose({ dirty, busy })

function load(policy: Policy | null) {
  base.value = { ...(policy || defaults) }
  draft.value = { ...base.value }
  error.value = ''
}
// 浏览器收到其他设备发来的更新时，不要覆盖尚未保存的表单。
watch(() => state.policy, value => {
  if (!value || (!busy.value && !dirty.value)) load(value)
}, { immediate: true })
watch(() => draft.value.allowPermanent, enabled => {
  if (!enabled && !draft.value.grantHours) draft.value.grantHours = 24
})
async function save(reset = false) {
  if (!available.value || !state.policy || stale.value) return
  if (reset && !await confirmDialog('恢复整个站点的默认设置并立即保存？账号、设备和现有授权会保留。',
    { title: '恢复站点默认设置', confirmText: '恢复并保存', danger: true })) return
  if (!available.value || stale.value) return
  busy.value = true
  error.value = ''
  const policy = reset ? defaults : { ...draft.value }
  try {
    await savePolicy(policy, base.value)
    load(policy)
    alertUser(reset ? '已恢复站点默认设置' : '站点设置已保存')
  } catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
</script>

<template>
  <div v-if="state.admin" class="stack system">
    <form v-if="state.policy" class="stack" @submit.prevent="save()">
      <div class="row spread wrap"><strong>站点信息</strong><span class="chip">整个站点</span></div>
      <fieldset class="stack" :disabled="!available">
        <label class="field">站点名称<input v-model.trim="draft.name" class="control" required maxlength="60" /></label>
        <label class="field">登录页欢迎语<textarea v-model.trim="draft.welcome" class="control" rows="2" maxlength="300" placeholder="可选，最多 300 个字符" /></label>
        <label class="field">系统公告<textarea v-model.trim="draft.announcement" class="control" rows="3" maxlength="1000" placeholder="留空关闭公告，最多 1000 个字符" /></label>
        <p class="small muted">欢迎语和公告会公开显示，请勿填写敏感信息。</p>
        <hr class="line" />
        <strong>有效期与授权</strong>
        <p class="small muted">修改仅影响新登录、新配对码、新的待授权设备和新签发的授权。</p>
        <div class="form-grid">
          <label class="field">登录有效期（天）<input type="number" class="control" v-model.number="draft.loginDays" min="1" max="365" required /></label>
          <label class="field">配对码有效期（分钟）<input type="number" class="control" v-model.number="draft.pairMinutes" min="1" max="60" required /></label>
          <label class="field">待授权设备保留时间（小时）<input type="number" class="control" v-model.number="draft.pendingHours" min="1" max="720" required /></label>
          <label class="field">默认授权期限（小时）<input type="number" class="control" v-model.number="draft.grantHours" :min="draft.allowPermanent ? 0 : 1" max="8760" required /></label>
        </div>
        <div>
          <label class="check"><input type="checkbox" v-model="draft.allowPermanent" />允许普通账号长期授权</label>
          <p class="small muted">普通账号按浏览器和主机分别授权。{{ draft.allowPermanent ? '默认期限填 0 表示长期有效。' : '默认期限为 1 至 8760 小时。' }}</p>
        </div>
        <hr class="line" />
        <div>
          <label class="check"><input type="checkbox" v-model="draft.autoCheck" />自动检查服务端更新</label>
          <p class="small muted">未配置自定义签名发布源时，默认从 GitHub 项目（lengyuesky/vibe-remote）检查最新稳定版。每天检查一次，安装前仍需确认。</p>
        </div>
      </fieldset>
      <p v-if="error" role="alert" class="note error">{{ error }}</p>
      <div class="note warning" v-if="stale && !busy">
        <span class="grow">站点设置已在其他设备更新。请重新载入后再编辑。</span>
        <button type="button" class="btn small" @click="load(state.policy)">重新载入</button>
      </div>
      <div class="row spread wrap">
        <button class="btn small ghost" type="button" :disabled="!available || !!stale" @click="save(true)"><RotateCcw />恢复默认值</button>
        <button class="btn primary" type="submit" :disabled="!available || !!stale || !dirty || !draft.name.trim()"><LoaderCircle v-if="busy" class="spin" />保存站点设置</button>
      </div>
    </form>
    <p v-else class="note warning">请升级服务端以使用站点设置和账号管理。</p>
    <hr class="line" />
    <AccountManager />
    <template v-if="state.deployment">
      <hr class="line" />
      <div class="row spread"><strong>部署信息</strong><span class="chip">只读</span></div>
      <dl class="box small">
        <dt>站点地址</dt><dd>{{ state.deployment.origin }}</dd>
        <dt>监听地址</dt><dd>{{ state.deployment.listen }}</dd>
        <dt>内置 TLS</dt><dd>{{ state.deployment.tls ? '已启用' : '未启用' }}</dd>
        <dt>数据目录</dt><dd>{{ state.deployment.dataDir }}</dd>
      </dl>
    </template>
  </div>
</template>

<style scoped>
fieldset { margin: 0; border: 0; padding: 0; }
dl { margin: 0; display: grid; grid-template-columns: max-content minmax(0,1fr); gap: 10px 20px; }
dt { color: var(--muted); }
dd { margin: 0; overflow-wrap: anywhere; font-family: var(--mono); }
</style>
