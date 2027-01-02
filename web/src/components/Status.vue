<script setup lang="ts">
import { computed } from 'vue'
import { CircleAlert, CircleHelp, LoaderCircle, ShieldQuestion, CircleCheck, CircleDashed, Moon } from 'lucide-vue-next'
import { displayStatus, statusLabel } from '../ui'
import type { Session } from '../groups'
const props = defineProps<{ session: Session; text?: boolean }>()
const display = computed(() => displayStatus(props.session))
</script>
<template>
  <span v-if="text || session.unread || (display !== 'idle' && display !== 'pinned')" class="session-status" :class="display" :title="statusLabel[display]" :aria-label="statusLabel[display]">
    <ShieldQuestion v-if="display === 'approval'" />
    <CircleHelp v-else-if="display === 'question'" />
    <LoaderCircle v-else-if="display === 'running' || display === 'background'" class="spin" />
    <CircleAlert v-else-if="['interrupted', 'error'].includes(display)" />
    <i v-else-if="session.unread" class="dot unread" />
    <Moon v-else-if="display === 'sleeping'" />
    <CircleDashed v-else-if="display === 'ended' || display === 'unstarted'" />
    <CircleCheck v-else-if="text" />
    <template v-if="text">{{ statusLabel[display] }}</template>
  </span>
</template>
