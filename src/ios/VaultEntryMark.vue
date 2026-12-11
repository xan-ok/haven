<script setup>
import apertureMark from "../../docs/design-review/haven-ios-brand-phase-0.5/assets/aperture-mark.svg?raw";

defineProps({ compact: Boolean });
</script>

<template>
  <div class="vault-entry-mark" :class="{ 'vault-entry-mark--compact': compact }">
    <!-- Static, repository-owned artwork. The adjacent wordmark provides the name. -->
    <span class="vault-entry-mark__glyph" aria-hidden="true" v-html="apertureMark"></span>
    <span>Haven</span>
  </div>
</template>
