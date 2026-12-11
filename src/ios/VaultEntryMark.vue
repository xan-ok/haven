<script setup>
defineProps({ compact: Boolean });
</script>

<template>
  <div class="vault-entry-mark" :class="{ 'vault-entry-mark--compact': compact }">
    <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <path
        d="M4 19V8a4 4 0 0 1 4-4h7M20 5v11a4 4 0 0 1-4 4H9M13 4l-2 5m2 6-2 5"
        stroke="currentColor"
        stroke-width="1.65"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
    <span>Haven</span>
  </div>
</template>
