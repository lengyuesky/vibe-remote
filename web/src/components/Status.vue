<script setup lang="ts">
import { CircleAlert, CircleHelp, LoaderCircle, ShieldQuestion, CircleCheck, CircleDashed } from 'lucide-vue-next'
import { statusLabel } from '../ui'
import type { Session } from '../groups'
defineProps<{ session:Session; text?:boolean }>()
</script>
<template>
  <span class="session-status" :class="session.status" :title="statusLabel[session.status]">
    <ShieldQuestion v-if="session.status === 'approval'" />
    <CircleHelp v-else-if="session.status === 'question'" />
    <LoaderCircle v-else-if="session.status === 'running'" class="spin" />
    <CircleAlert v-else-if="['interrupted', 'error'].includes(session.status)" />
    <i v-else-if="session.unread" class="dot unread" />
    <CircleDashed v-else-if="session.status === 'ended'" />
    <CircleCheck v-else-if="text" />
    <template v-if="text">{{ statusLabel[session.status] }}</template>
  </span>
</template>
