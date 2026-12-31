<script setup lang="ts">
defineProps<{ online?: boolean }>()
</script>

<template>
  <svg class="link-art" :class="{ live: online }" viewBox="0 0 284 152" fill="none" aria-hidden="true">
    <defs>
      <pattern id="tiles" width="48" height="24" patternUnits="userSpaceOnUse">
        <path d="M0 0 48 24M0 24 48 0" stroke="currentColor" stroke-opacity=".15" stroke-width=".65" />
      </pattern>
      <radialGradient id="fade"><stop offset=".38" stop-color="white"/><stop offset="1" stop-color="white" stop-opacity="0"/></radialGradient>
      <mask id="floor"><ellipse cx="146" cy="92" rx="150" ry="64" fill="url(#fade)" /></mask>
      <linearGradient id="face" x2=".95" y2="1">
        <stop stop-color="#f5fbff"/><stop offset="1" stop-color="#c9dfff"/>
      </linearGradient>
      <linearGradient id="side" x2="1" y2=".4">
        <stop stop-color="#84b1ff"/><stop offset="1" stop-color="#4279ed"/>
      </linearGradient>
      <linearGradient id="glass" x1="0" y1="1" x2="1" y2="0">
        <stop stop-color="#1d48b9"/><stop offset="1" stop-color="#357ffd"/>
      </linearGradient>
      <g id="layer" stroke-linejoin="round">
        <path d="m0 0 34 17 34-17v10l-34 17L0 10Z" fill="url(#side)" stroke="#4675db"/>
        <path d="m0 0 34 17v10L0 10Z" fill="#a8c9ff"/>
        <path d="m0 0 34-17L68 0 34 17Z" fill="url(#face)" stroke="#82aafa"/>
        <path d="m5 7 9 4.5" stroke="#4d82ef" stroke-linecap="round" stroke-width="2"/>
        <circle cx="54" cy="12" r="1.7" fill="#e4fbff"/><circle cx="60" cy="9" r="1.7" fill="#6bffda"/>
      </g>
    </defs>
    <path d="M0 0h284v152H0z" mask="url(#floor)" fill="url(#tiles)" />
    <path d="m117 100 18 9q5 2 10 0l45-23" stroke="currentColor" stroke-width="2" stroke-dasharray="4 4" stroke-linecap="round" class="signal"/>
    <path d="m171 87 35 18 42-21-34-18Z" fill="#2362c9" opacity=".12"/>
    <use href="#layer" x="173" y="70"/><use href="#layer" x="173" y="56"/><use href="#layer" x="173" y="42"/>
    <path d="m194 42 13-6.5 13 6.5-13 6.5Z" fill="#fff" stroke="#81abfc"/>
    <path d="m202 42 5-2.5 5 2.5-5 2.5Z" fill="#649aff"/>
    <g stroke-linejoin="round" stroke-linecap="round">
      <path d="m27 105 67 35 54-27-69-34Z" fill="#1644a0" opacity=".14"/>
      <path d="m31 97 41-20 70 35v5l-41 20-70-35Z" fill="url(#side)" stroke="#618fe2"/>
      <path d="m31 97 41-20 70 35-41 20Z" fill="url(#face)" stroke="#7ba5f8"/>
      <path d="m52 96 18-9 53 26-18 9Z" fill="#90b9ff"/>
      <path d="m58 93 52 26m-46-29 52 26m-46-23-11 5m22 0-11 5m23 1-11 5m23 1-11 5m23 1-11 5" stroke="#cee1ff"/>
      <path d="m58 107 7-3.5 17 8.5-7 3.5Z" fill="#aacaff"/>
      <path d="m72 77-3-54q0-5 6-5l65 32q5 2 5 8l-3 54Z" fill="url(#side)" stroke="#417be1"/>
      <path d="m70 78-4-53q0-5 5-4l64 32q5 2 5 7l2 52Z" fill="#ddecff" stroke="#80a8f6"/>
      <path d="m74 76-4-50 66 33 2 49Z" fill="url(#glass)"/>
      <path d="m83 51 7 10-7 3m12 6 12 6" stroke="white" stroke-width="3.2"/>
      <path d="m120 33 7-3.5m-8-2-1-7m-5 7-5-6" stroke="currentColor" stroke-width="2"/>
      <circle cx="148" cy="107.4" r="4" fill="currentColor" stroke="#fff" stroke-width="1.6"/>
    </g>
  </svg>
</template>
