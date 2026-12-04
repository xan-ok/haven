<script setup>
defineProps({ active: Boolean });
</script>

<template>
  <Teleport v-if="active" defer to="#ios-task-dock">
    <div class="aperture-dock" role="group" aria-label="浏览操作">
      <slot />
    </div>
  </Teleport>
</template>
