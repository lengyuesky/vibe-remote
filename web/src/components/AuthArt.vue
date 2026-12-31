<script setup lang="ts">
import { ref, onMounted, onUnmounted } from 'vue'

const art = ref<HTMLCanvasElement>()
function draw() {
  const canvas = art.value
  const ctx = canvas?.getContext('2d')
  if (!canvas || !ctx || !canvas.clientWidth) return
  const w = canvas.clientWidth
  const h = canvas.clientHeight
  const scale = Math.min(window.devicePixelRatio, 2)
  canvas.width = w * scale
  canvas.height = h * scale
  ctx.scale(scale, scale)
  ctx.fillStyle = '#0c1523'
  ctx.fillRect(0, 0, w, h)
  const glow = ctx.createRadialGradient(w * .6, h * .65, 0, w * .6, h * .65, Math.max(w, h) * .65)
  glow.addColorStop(0, '#154d79aa')
  glow.addColorStop(1, '#10233700')
  ctx.fillStyle = glow
  ctx.fillRect(0, 0, w, h)
  ctx.fillStyle = '#a9e8ff28'
  for (let x = w / 2 % 22; x < w; x += 22) {
    for (let y = 0; y < h; y += 22) ctx.fillRect(x, y, 1.2, 1.2)
  }
  ctx.globalCompositeOperation = 'screen'
  const waveHeight = Math.min(w * .41, h * .32)
  for (let j = 0; j < 92; j++) {
    const t = j / 91
    const gradient = ctx.createLinearGradient(0, 0, w, 0)
    gradient.addColorStop(0, '#4070fa72')
    gradient.addColorStop(.26, '#4ab6fa95')
    gradient.addColorStop(.55, '#57fcdda0')
    gradient.addColorStop(.84, '#4b8affe0')
    gradient.addColorStop(1, '#537bff54')
    ctx.strokeStyle = gradient
    ctx.globalAlpha = .25 + .66 * (1 - t) ** 2 + .07 * Math.sin(t * 5)
    ctx.lineWidth = j % 13 === 0 ? 1.15 : .75
    ctx.beginPath()
    for (let x = -2; x <= w + 2; x += 2) {
      const u = x / w
      const envelope = Math.exp(-(((u - .62) / .42) ** 2))
      const y = h * .56 + waveHeight * (t * .9 - .4 + .32 * Math.sin(u * 6 + t * 2) + envelope * (.79 * Math.sin(u * 9.2 + t * 3.3 - 1.2) - .24 * Math.cos(u * 13 + t * 7)))
      ctx.lineTo(x, y)
    }
    ctx.stroke()
  }
}
const observer = new ResizeObserver(draw)
onMounted(() => { if (art.value) observer.observe(art.value) })
onUnmounted(() => observer.disconnect())
</script>
<template><canvas ref="art" aria-hidden="true" /></template>
<style scoped>canvas { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; }</style>
