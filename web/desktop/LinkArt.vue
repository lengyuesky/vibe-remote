<script setup lang="ts">
import RemoteLandscape from '../src/components/RemoteLandscape.vue'
</script>

<template>
  <div class="vista" aria-hidden="true"><RemoteLandscape/></div>
</template>

<style scoped>
.vista {
  position: absolute;
  inset: auto 0 0 auto;
  width: 61%;
  max-height: 125%;
  overflow: hidden;
  pointer-events: none;
  -webkit-mask-image: linear-gradient(to right, transparent, #000 52%);
  mask-image: linear-gradient(to right, transparent, #000 52%);
}
.vista .landscape { aspect-ratio: 9 / 4; }
.intro .vista { width: 53%; max-width: 344px; }
.hero .vista { max-width: 432px; }
</style>
