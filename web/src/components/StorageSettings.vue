<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { Download, RefreshCw, Upload } from 'lucide-vue-next'
import { exportPreferences, importPreferences } from '../preferences'
import { confirmDialog } from '../dialog'
import { cacheCategories, clearCategory, measureCache, type CacheCategory } from '../secure'
import { alertUser, bytes, report } from '../ui'

const file = ref<HTMLInputElement>()
const categories = Object.keys(cacheCategories) as CacheCategory[]
const sizes = ref<Awaited<ReturnType<typeof measureCache>>[]>([])
const total = computed(() => sizes.value.reduce((n, item) => n + item.size, 0))
const busy = ref(false)
async function measure(clear?: CacheCategory) {
  if (busy.value) return
  if (clear && !await confirmDialog('清理此浏览器中的“' + cacheCategories[clear] + '”缓存？重新联网后可生成新缓存。',
    { title: '清理本地缓存', confirmText: '清理', danger: true })) return
  busy.value = true
  try {
    if (clear) await clearCategory(clear)
    sizes.value = await Promise.all(categories.map(measureCache))
    if (clear) alertUser('已清理本地缓存')
  } catch (err) { report(err) }
  finally { busy.value = false }
}
onMounted(() => measure())

function download() {
  const link = document.createElement('a')
  link.href = URL.createObjectURL(new Blob([exportPreferences()], { type: 'application/json' }))
  link.download = 'vibe-preferences.json'
  link.click()
  setTimeout(() => URL.revokeObjectURL(link.href), 1000)
}
async function load() {
  const selected = file.value?.files?.[0]
  if (!selected || !file.value) return
  file.value.value = ''
  try {
    if (selected.size > 64 * 1024) throw new Error('偏好文件不能超过 64 KB')
    const text = await selected.text()
    if (!await confirmDialog('用文件中的偏好更新当前设置？已开启同步的账号偏好也会更新。',
      { title: '导入偏好', confirmText: '导入' })) return
    importPreferences(text)
    alertUser('已导入个人偏好')
  } catch (err) { report(err instanceof SyntaxError ? '无法解析偏好文件' : err) }
}
</script>

<template>
  <section class="stack">
    <div class="row spread"><strong>个人偏好</strong><span class="chip">当前设备和账号</span></div>
    <p class="small muted">仅包含界面、快捷键和工具显示等偏好。凭据、双重验证、主机授权、智能体配置和会话记录均不导出。</p>
    <div class="row wrap">
      <button class="btn" @click="download"><Download />导出偏好</button>
      <button class="btn" @click="file?.click()"><Upload />导入偏好</button>
      <input hidden ref="file" type="file" accept=".json,application/json" @change="load" />
    </div>
    <hr class="line" />
    <div class="row spread wrap">
      <strong>本机离线缓存 <span v-if="sizes.length">· {{ bytes(total) }}</span></strong>
      <button class="icon" :disabled="busy" aria-label="刷新缓存用量" @click="measure()"><RefreshCw :class="{ spin: busy }" /></button>
    </div>
    <div class="box stack" v-if="sizes.length">
      <div class="row spread" v-for="item in sizes" :key="item.category">
        <div>{{ cacheCategories[item.category] }}<p class="muted small">{{ item.count }} 项 · {{ bytes(item.size) }}</p></div>
        <button class="btn small" :disabled="busy || !item.count" @click="measure(item.category)">清理</button>
      </div>
    </div>
    <p class="small muted">统计当前浏览器中上述加密缓存的大小。清理会影响下次离线查看和恢复。当前打开的内容仍保留，后续使用时会重新缓存。</p>
    <p class="note">清理会保留草稿、操作回执、登录信息和主机授权。主机文件及智能体原生历史不受影响。</p>
  </section>
</template>
