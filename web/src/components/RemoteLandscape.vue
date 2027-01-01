<script setup lang="ts">
import { useId } from 'vue'

// 登录页、工作台和桌面窗口可以同时挂载，渐变只引用本实例的定义。
const id = useId()
</script>

<template>
  <svg class="landscape" viewBox="0 0 900 400" preserveAspectRatio="none" fill="none" aria-hidden="true">
    <defs>
      <linearGradient :id="id + '-far'" x2="0" y2="1">
        <stop stop-color="var(--far)" /><stop offset="1" stop-color="var(--mist)" />
      </linearGradient>
      <linearGradient :id="id + '-mid'" x2=".1" y2="1">
        <stop stop-color="var(--mid)" /><stop offset="1" stop-color="var(--far)"/>
      </linearGradient>
      <linearGradient :id="id + '-near'" x1=".92" y1=".2" x2=".1" y2=".85">
        <stop stop-color="var(--near)" /><stop offset="1" stop-color="var(--mid)" />
      </linearGradient>
      <radialGradient :id="id + '-light'">
        <stop stop-color="var(--sun)" stop-opacity=".72" /><stop offset="1" stop-color="var(--sun)" stop-opacity="0" />
      </radialGradient>
    </defs>
    <circle cx="624" cy="147" r="144" :fill="'url(#' + id + '-light)'"/>
    <circle cx="624" cy="147" r="43" fill="var(--sun)"/>
    <g stroke="var(--sun)" stroke-width="2" stroke-linecap="round" opacity=".72">
      <path d="M497 158h115m-153 5h56m136-35h72m-40-6h19"/>
    </g>
    <path d="M0 188 73 202 115 196 189 214 235 212 283 197 312 198 345 185 405 202 444 185 475 183 519 165 536 170 567 156 603 172 627 166 692 192 737 190 802 162 900 173V400H0Z" :fill="'url(#' + id + '-far)'"/>
    <path d="M0 151 51 174 91 181 134 204 167 212 191 226 225 224 248 233 316 239 422 260 470 253 549 231 621 216 654 213 710 186 730 188 758 173 789 151 811 154 842 140 879 133 900 120V400H0Z" :fill="'url(#' + id + '-mid)'" opacity=".72"/>
    <path d="M0 211 59 224 85 236 130 243 186 267 218 269 255 259 296 258 337 239 379 228 418 231 460 244 490 248 555 271 644 290 742 312 900 284V400H0Z" :fill="'url(#' + id + '-mid)'"/>
    <path d="M0 344 139 337 270 322 367 313 447 283 479 284 538 269 593 260 635 247 671 245 732 212 771 203 800 187 826 182 864 159 900 153V400H0Z" :fill="'url(#' + id + '-near)'"/>
    <path d="M0 248 42 258 90 277 135 280 195 297 271 304 321 317 360 316 428 340 522 355 620 383 714 400H0Z" fill="var(--near)"/>
    <path d="M0 290 47 313 111 323 169 341 215 342 293 365 364 375 477 400H0ZM490 400 572 368 632 357 672 339 702 337 791 309 820 302 864 277 900 262V400Z" fill="var(--front)"/>
    <g stroke="var(--link)" stroke-linecap="round">
      <path d="M100 276Q239 145 381 228Q578 40 768 204" stroke-width="1.8" stroke-dasharray="4 7" opacity=".68"/>
      <g v-for="[x, y] of [[100,276], [381,228], [768,204]]" :key="x" :transform="'translate(' + x + ' ' + y + ')'">
        <circle r="14" fill="var(--sun)" stroke="none" opacity=".27"/>
        <circle r="6" fill="var(--link)" stroke="white" stroke-width="3"/>
      </g>
    </g>
  </svg>
</template>

<style scoped>
.landscape {
  display: block;
  width: 100%;
  pointer-events: none;
  --mist: #eff6ff;
  --far: #bcd6ff;
  --mid: #85b3f6;
  --near: #497de0;
  --front: #305ccb;
  --sun: #fffcf0;
  --link: #2959c5;
}
:root[data-theme="dark"] .landscape {
  --mist: #213958; --far: #33558a; --mid: #264880; --near: #1b3565; --front: #122448;
  --sun: #d1e6ff; --link: #8ac7ff;
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme]) .landscape {
    --mist: #213958; --far: #33558a; --mid: #264880; --near: #1b3565; --front: #122448;
    --sun: #d1e6ff; --link: #8ac7ff;
  }
}
</style>
