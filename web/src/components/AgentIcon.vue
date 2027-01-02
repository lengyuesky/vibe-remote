<script setup lang="ts">
import { Command, Asterisk, Pi, CodeXml, SquareTerminal, Box } from 'lucide-vue-next'
defineProps<{ id: string }>()
</script>
<template>
  <span class="agent-icon" :class="id"><Command v-if="id === 'codex'" /><Asterisk v-else-if="id === 'claude'" /><Pi v-else-if="id === 'pi'" /><CodeXml v-else-if="id === 'opencode'" /><SquareTerminal v-else-if="id === 'shell'" /><Box v-else /></span>
</template>
<style scoped>
.agent-icon.opencode { color: #087c82; }
html[data-theme=dark] .agent-icon.opencode { color: #68d8d0; }
.agent-icon.pi { color: #7441bc; }
html[data-theme=dark] .agent-icon.pi { color: #c7a2ff; }
</style>
