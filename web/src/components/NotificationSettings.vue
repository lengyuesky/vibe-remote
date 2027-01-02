<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { LoaderCircle, RotateCcw } from 'lucide-vue-next'
import { push, state } from '../bridge'
import { confirmDialog } from '../dialog'
import { alertUser, errorText } from '../ui'

const kinds = { approval: '等待审批', question: '等待回答', complete: '任务完成', error: '任务失败', offline: '主机离线' }
const selected = ref<string[]>([])
const sound = ref(true)
const muted = ref(false)
const start = ref('')
const end = ref('')
const offset = -new Date().getTimezoneOffset()
const busy = ref(false)
const error = ref('')
const time = (n: number) => [Math.floor(n / 60), n % 60].map(x => String(x).padStart(2, '0')).join(':')
function minutes(value: string) {
  const [h, m] = value.split(':').map(Number)
  return h * 60 + m
}
const subscription = computed(() => ({ events: state.pushKinds, quiet: state.pushQuiet, silent: state.pushSilent }))
const base = ref(subscription.value)
const stale = computed(() => JSON.stringify(subscription.value) !== JSON.stringify(base.value))
function reload() {
  base.value = subscription.value
  const { events, quiet, silent } = base.value
  selected.value = [...events]
  sound.value = !silent
  muted.value = !!quiet
  start.value = time(quiet?.start ?? 1320)
  end.value = time(quiet?.end ?? 420)
  error.value = ''
}
reload()
const dirty = computed(() => {
  const { events, quiet, silent } = base.value
  if (selected.value.length !== events.length || selected.value.some(k => !events.includes(k))) return true
  if (!selected.value.length) return false
  return sound.value === silent || muted.value !== !!quiet ||
    (!!quiet && (minutes(start.value) !== quiet.start || minutes(end.value) !== quiet.end))
})
watch([stale, dirty], () => {
  if (stale.value && !busy.value && !dirty.value) reload()
})
defineExpose({ dirty, busy })
async function save(reset = false) {
  if (!state.connected || busy.value || stale.value) return
  if (reset && !await confirmDialog('恢复通知默认值并取消此浏览器的推送订阅？',
    { title: '恢复通知默认值', confirmText: '恢复并取消订阅', danger: true })) return
  if (stale.value || !state.connected) return
  const events = reset ? [] : [...selected.value]
  const quiet = events.length && muted.value ? { start: minutes(start.value), end: minutes(end.value), offset } : null
  if (quiet && (!start.value || !end.value || quiet.start === quiet.end)) {
    error.value = '请选择不同的开始和结束时间。'
    return
  }
  busy.value = true
  error.value = ''
  try {
    await push(events, quiet, !!events.length && !sound.value)
    reload()
    alertUser(events.length ? '已更新通知订阅' : '已关闭推送')
  } catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
</script>

<template>
  <form class="stack" @submit.prevent="save()">
    <div class="row spread"><strong>浏览器推送</strong><span class="chip">当前设备</span></div>
    <p class="small muted">通知只显示通用提醒，点开后进入任务收件箱。</p>
    <p v-if="!state.pushSupported" class="note warning">{{ state.pushReason || '当前环境不支持 Web Push。' }}</p>
    <fieldset class="box stack" :disabled="!state.pushSupported || busy">
      <div class="form-grid">
        <label class="check" v-for="(label, key) of kinds" :key="key"><input type="checkbox" v-model="selected" :value="key" />{{ label }}</label>
      </div>
      <hr class="line" />
      <p v-if="state.pushSilent === undefined" class="small muted">{{ state.connected ? '请升级服务端以设置通知声音和定时免打扰。' : '连接服务端后可查看通知选项。' }}</p>
      <template v-else>
        <label class="check"><input type="checkbox" v-model="sound" :disabled="!selected.length" />允许通知声音</label>
        <p class="small muted">声音由浏览器和系统控制。部分设备可能忽略静音请求。</p>
        <label class="check"><input type="checkbox" v-model="muted" :disabled="!selected.length" />定时免打扰</label>
        <template v-if="muted && selected.length">
          <div class="form-grid">
            <label class="field">开始时间<input class="control" type="time" v-model="start" required /></label>
            <label class="field">结束时间<input class="control" type="time" v-model="end" required /></label>
          </div>
          <p class="small muted">服务端按保存时本机的时区偏移暂停推送，支持跨午夜。旅行或切换夏令时后请重新保存。</p>
          <p class="note warning" v-if="state.pushQuiet && state.pushQuiet.offset !== offset">当前时区已变化，重新保存可更新免打扰时段。</p>
        </template>
      </template>
    </fieldset>
    <div v-if="stale && !busy" class="note warning row wrap">
      <span class="grow">其他页面已修改通知设置。重新载入会放弃本页更改。</span>
      <button type="button" class="btn small" @click="reload">重新载入</button>
    </div>
    <p class="note error" role="alert" v-if="error">{{ error }}</p>
    <div class="row spread wrap">
      <button type="button" class="btn small ghost" :disabled="busy || stale || !state.connected || (!state.pushKinds.length && !dirty)" @click="save(true)"><RotateCcw />恢复默认值</button>
      <button class="btn primary" :disabled="busy || stale || !state.connected || !state.pushSupported || (!selected.length && !state.pushKinds.length)"><LoaderCircle v-if="busy" class="spin" />{{ selected.length ? '保存通知设置' : '关闭推送' }}</button>
    </div>
  </form>
</template>
<style scoped>
fieldset { min-inline-size: 0; margin: 0; }
.form-grid { row-gap: 6px; }
</style>
