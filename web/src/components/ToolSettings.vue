<script setup lang="ts">
import { alertUser, prefs } from '../ui'
import { toolLimits, validTerminalFamily, type toolSections } from '../toolPreferences'

defineProps<{ section: keyof typeof toolSections }>()

function setFamily(event: Event) {
  const input = event.target as HTMLInputElement
  if (validTerminalFamily(input.value)) prefs.terminalFamily = input.value
  else if (event.type === 'change') {
    input.value = prefs.terminalFamily
    alertUser('字体名称无效。多个字体请用英文逗号分隔。', true)
  }
}

function setScrollback(event: Event) {
  const input = event.target as HTMLInputElement
  if (input.value && input.validity.valid) prefs.terminalScrollback = input.valueAsNumber
  else input.value = String(prefs.terminalScrollback)
}
</script>

<template>
  <div class="stack">
    <template v-if="section === 'terminal'">
      <section class="box stack">
        <div class="row spread"><strong>终端显示</strong><span class="chip">当前设备</span></div>
        <label class="field">终端字体
          <input class="control" :value="prefs.terminalFamily" @input="setFamily" @change="setFamily"
            placeholder="系统等宽字体" maxlength="120" spellcheck="false" />
        </label>
        <label class="field">终端字号 · {{ prefs.terminal }} px
          <input type="range" v-model.number="prefs.terminal" :min="toolLimits.terminal[0]" :max="toolLimits.terminal[1]" />
        </label>
        <div class="form-grid">
          <label class="field">光标样式
            <select class="control" v-model="prefs.terminalCursor">
              <option value="block">方块</option><option value="bar">竖线</option><option value="underline">下划线</option>
            </select>
          </label>
          <label class="field">滚动缓冲区（行）
            <input class="control" type="number" inputmode="numeric" :value="prefs.terminalScrollback" @change="setScrollback"
              :min="toolLimits.terminalScrollback[0]" :max="toolLimits.terminalScrollback[1]" />
          </label>
        </div>
        <label class="check"><input type="checkbox" v-model="prefs.terminalBlink" />光标闪烁</label>
        <p class="small muted">最多保留 50,000 行。设为 0 只显示当前屏幕，不更改主机上的记录。</p>
      </section>
      <section class="box stack">
        <div class="row spread"><strong>复制与粘贴</strong><span class="chip">当前设备</span></div>
        <label class="check"><input type="checkbox" v-model="prefs.terminalCopy" />选中文本后自动复制</label>
        <label class="check"><input type="checkbox" v-model="prefs.terminalPaste" />粘贴含换行的内容前确认</label>
      </section>
    </template>
    <template v-else-if="section === 'editor'">
      <section class="box stack">
        <div class="row spread"><strong>代码显示</strong><span class="chip">当前设备</span></div>
        <label class="field">编辑器字号 · {{ prefs.editorSize }} px
          <input type="range" v-model.number="prefs.editorSize" :min="toolLimits.editorSize[0]" :max="toolLimits.editorSize[1]" />
        </label>
        <p class="small muted">触屏设备会保留最小字号，避免唤起键盘时页面自动放大。</p>
      </section>
      <section class="box stack">
        <div class="row spread"><strong>文本编辑</strong><span class="chip">当前账号</span></div>
        <label class="field">缩进宽度
          <select class="control" v-model.number="prefs.editorIndent">
            <option v-for="n in toolLimits.editorIndent[1]" :value="n" :key="n">{{ n }} 个空格</option>
          </select>
        </label>
        <label class="check"><input type="checkbox" v-model="prefs.editorWrap" />自动换行</label>
        <label class="check"><input type="checkbox" v-model="prefs.editorLines" />显示行号</label>
        <p class="small muted">缩进宽度用于新增缩进和制表符显示。已有内容会保留原样。</p>
      </section>
    </template>
    <template v-else>
      <section class="box stack">
        <div class="row spread"><strong>变更与差异</strong><span class="chip">当前账号</span></div>
        <div class="form-grid">
          <label class="field">差异展示
            <select class="control" v-model="prefs.gitDiff">
              <option value="unified">行内对比</option><option value="split">左右对比</option>
            </select>
          </label>
          <label class="field">刷新方式
            <select class="control" v-model="prefs.gitRefresh">
              <option value="auto">每 4 秒</option><option value="manual">手动刷新</option>
            </select>
          </label>
        </div>
        <label class="check"><input type="checkbox" v-model="prefs.gitWrap" />差异自动换行</label>
        <p class="small muted">自动刷新仅在面板可见时运行。使用手动刷新时，打开 Git 面板和完成操作后仍会读取状态。</p>
      </section>
      <section class="box stack">
        <div class="row spread"><strong>操作确认</strong><span class="chip">当前账号</span></div>
        <label class="check"><input type="checkbox" v-model="prefs.gitConfirmStage" />暂存和取消暂存前确认</label>
        <p class="small muted">提交、推送和删除工作树始终需要确认。</p>
      </section>
    </template>
  </div>
</template>
