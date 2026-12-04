<script setup>
import { IOS_TABS } from "../lib/iosWorkspace.js";

defineProps({ active: { type: String, required: true } });
defineEmits(["select"]);

const icons = {
  photos: "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Zm-2 12 5-5 4 4 3-3 6 6M16 8h.01",
  files: "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z",
  search: "M16 10a6 6 0 1 1-12 0 6 6 0 0 1 12 0Zm-2 4 6 6",
  settings: "M5 6h14M5 12h14M5 18h14M9 4v4m6 2v4m-6 2v4",
};
</script>

<template>
  <nav class="ios-tabs" aria-label="保险库导航">
    <button
      v-for="item in IOS_TABS"
      :key="item.id"
      type="button"
      :aria-current="active === item.id ? 'page' : undefined"
      @click="$emit('select', item.id)"
    >
      <span class="ios-tabs__icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none">
          <path :d="icons[item.id]" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </span>
      {{ item.label }}
    </button>
  </nav>
</template>
