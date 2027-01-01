<script setup lang="ts">
import { LockKeyhole } from 'lucide-vue-next'
import { state } from '../bridge'
import RemoteLandscape from './RemoteLandscape.vue'
</script>

<template>
  <section class="art">
    <div class="wordmark row"><img alt="" src="/icon-192.png" /><span class="ellipsis" :title="state.site.name">{{ state.site.name }}</span></div>
    <div class="intro">
      <strong>远程开发工作台</strong>
      <span class="row"><LockKeyhole />端到端加密</span>
    </div>
    <RemoteLandscape />
  </section>
</template>

<style scoped>
.art {
  position: relative;
  isolation: isolate;
  overflow: hidden;
  color: #172d55;
  background: linear-gradient(165deg, #f1f7ff 6%, #dfecff 58%, #bbd8ff);
  padding: clamp(32px, 4.8vw, 96px);
}
:root[data-theme="dark"] .art {
  color: #eef5ff;
  background: linear-gradient(160deg, #121e32 8%, #1a3157 62%, #2e5390);
}
.wordmark { font-size: 22px; font-weight: 640; letter-spacing: -.8px; gap: 11px; }
.wordmark img { width: 38px; height: 38px; border-radius: 11px; }
.intro { position: absolute; top: 32%; }
.intro strong { font-size: clamp(29px, 3vw, 52px); font-weight: 600; line-height: 1.35; letter-spacing: .015em; }
.intro span { margin-top: 16px; opacity: .77; font-size: 14px; }
.landscape { position: absolute; right: -7%; bottom: 0; width: max(118%, 93vh); height: auto; z-index: -1; }
@media (min-width: 851px) and (max-aspect-ratio: 5/4) {
  .landscape { right: -25%; width: 165%; }
}
@media (min-width: 851px) and (min-aspect-ratio: 2/1) {
  .intro { top: 27%; }
  .landscape { width: 105%; bottom: -6%; }
}
@media (min-width: 851px) and (max-height: 510px) {
  .intro { display: none; }
  .art { padding-top: 28px; }
}
@media (max-width: 850px) {
  .art { flex: none; padding: max(21px, env(safe-area-inset-top)) 7vw; height: clamp(112px, 19dvh, 185px); }
  .wordmark { font-size: 20px; gap: 9px; }
  .wordmark img { width: 32px; height: 32px; border-radius: 9px; }
  .intro strong { display: none; }
  .intro { position: static; }
  .intro span { font-size: 12px; margin-top: 9px; gap: 6px; }
  .intro svg { width: 14px; }
  .landscape { width: clamp(345px, 94vw, 590px); right: -7%; bottom: -14%; mask-image: linear-gradient(90deg,transparent,#000 47%); }
}
@media (max-width: 850px) and (max-height: 600px) {
  .art { height: auto; padding-block: max(14px, env(safe-area-inset-top)) 14px; }
  .intro { display: none; }
  .landscape { width: 285px; bottom: -29px; }
}
</style>
