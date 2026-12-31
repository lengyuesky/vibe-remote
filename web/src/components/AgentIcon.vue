<script setup lang="ts">
import { Command, Asterisk, SquareTerminal, Box } from 'lucide-vue-next'
defineProps<{ id: string }>()
</script>
<template>
  <span class="agent-icon" :class="id"><Command v-if="id === 'codex'" /><Asterisk v-else-if="id === 'claude'" /><SquareTerminal v-else-if="id === 'shell'" /><Box v-else /></span>
</template>
