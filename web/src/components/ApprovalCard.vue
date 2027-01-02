<script setup lang="ts">
import { computed, reactive, ref, useId } from 'vue'
import { ShieldQuestion, LoaderCircle } from 'lucide-vue-next'
import { updateSession } from '../catalog'
import type { Approval, Session } from '../groups'
import { errorText } from '../ui'
import ReviewText from './ReviewText.vue'
const props = defineProps<{ request: Approval; session: Session; hostId: string; enabled: boolean }>()
const choices = reactive<Record<string, string[]>>({})
const custom = reactive<Record<string, string>>({})
const busy = ref(false)
const error = ref('')
const group = useId()
const answers = computed(() => Object.fromEntries(props.request.questions.map(q => [q.id, custom[q.id]?.trim() ? [custom[q.id].trim()] : choices[q.id] || []])))
function choose(id: string, option: string, multi: boolean) {
  const selected = new Set(multi ? choices[id] : [])
  if (selected.has(option)) selected.delete(option)
  else selected.add(option)
  choices[id] = [...selected]
  custom[id] = ''
}
async function answer(allow: boolean) {
  if (busy.value || !props.enabled) return
  busy.value = true
  error.value = ''
  try {
    await updateSession(props.hostId, props.session, 'answer', {
      approvalId: props.request.id, allow, answers: props.request.questions.length ? answers.value : undefined,
    })
  }
  catch (err) { error.value = errorText(err) }
  finally { busy.value = false }
}
</script>
<template>
  <div class="approval-box stack">
    <strong class="row warning"><ShieldQuestion />{{ request.title }}</strong>
    <ReviewText v-if="request.detail" :text="request.detail" aria-label="请求详情" />
    <div v-for="q of request.questions" :key="q.id" class="question">
      <strong>{{ q.text }}</strong><span v-if="q.multi" class="small muted">（可多选）</span>
      <label class="check" v-for="option in q.options" :key="option"><input :type="q.multi ? 'checkbox' : 'radio'" :disabled="!enabled || busy" :name="group + q.id" :checked="!custom[q.id] && choices[q.id]?.includes(option)" @change="choose(q.id, option, q.multi)" />{{ option }}</label>
      <input v-if="session.agent !== 'pi' || !q.options.length" class="control" v-model="custom[q.id]" :aria-label="q.text" :placeholder="q.options.length ? '或输入其他回答' : '输入回答'" :disabled="!enabled || busy" />
    </div>
    <p class="note error" v-if="error">{{ error }}</p>
    <div class="row wrap">
      <button class="btn small danger" :disabled="busy || !enabled" @click="answer(false)">{{ request.questions.length ? '取消' : '拒绝' }}</button>
      <button class="btn primary small" :disabled="busy || !enabled || Object.values(answers).some(a => !a.length)" @click="answer(true)"><LoaderCircle v-if="busy" class="spin" />{{ request.questions.length ? '提交回答' : '允许本次' }}</button>
    </div>
  </div>
</template>
<style scoped>
.approval-box { padding: 13px 15px; border-radius: 11px; background: color-mix(in srgb,var(--warning),var(--surface) 96%); border: 1px solid color-mix(in srgb,var(--warning),var(--surface) 53%); gap: 10px; overflow-wrap: anywhere; }
pre { flex: none; min-width: 0; max-height: clamp(110px, 34dvh, 440px); overflow: auto; padding: 10px; white-space: pre-wrap; overflow-wrap: anywhere; font-size: 13px; line-height: 1.6; background: var(--panel); border-radius: 7px; }
.question { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px; }
.check input { flex: none; }
</style>
