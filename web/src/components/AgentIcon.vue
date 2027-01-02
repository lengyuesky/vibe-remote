<script setup lang="ts">
import { Command, Asterisk, Pi, SquareTerminal, Box } from 'lucide-vue-next'
defineProps<{ id: string }>()
</script>
<template>
  <span class="agent-icon" :class="id"><Command v-if="id === 'codex'" /><Asterisk v-else-if="id === 'claude'" /><Pi v-else-if="id === 'pi'" /><SquareTerminal v-else-if="id === 'shell'" /><Box v-else /></span>
</template>
<style scoped>
.agent-icon.pi { color: #7441bc; }
html[data-theme=dark] .agent-icon.pi { color: #c7a2ff; }
</style>
