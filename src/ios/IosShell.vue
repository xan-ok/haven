<script setup>
import { computed, onBeforeUnmount, watchEffect } from "vue";
import HomeView from "../views/HomeView.vue";
import { activeTheme } from "../theme/manager.js";
import { iosThemeCss } from "./appearance.js";
import "./iosShell.css";
import "./aperture.css";
import "./vaultEntry.css";

const props = defineProps({ darkDefault: Boolean });
const aperturePalette = computed(() =>
  props.darkDefault ? "ink" : activeTheme.value.id === "snow" ? "paper" : "custom"
);

// Existing dialogs teleport to body. Apply the same platform-only tokens there
// so dialogs and the underlying workspace always have the same theme.
const body = document.body;
body.classList.add("ios-native");
const viewport = document.querySelector('meta[name="viewport"]');
const previousViewport = viewport?.content;
if (viewport) viewport.content = "width=device-width, initial-scale=1.0, viewport-fit=cover";
watchEffect((onCleanup) => {
  if (!props.darkDefault) return;
  const previous = new Map();
  for (const [name, value] of Object.entries(iosThemeCss)) {
    const property = name === "colorScheme" ? "color-scheme" : name;
    previous.set(property, body.style.getPropertyValue(property));
    body.style.setProperty(property, value);
  }
  onCleanup(() => {
    for (const [property, value] of previous) {
      if (value) body.style.setProperty(property, value);
      else body.style.removeProperty(property);
    }
  });
});
onBeforeUnmount(() => {
  body.classList.remove("ios-native");
  if (viewport) viewport.content = previousViewport;
});
</script>

<template>
  <div class="ios-shell" :data-aperture-palette="aperturePalette">
    <HomeView ios />
  </div>
</template>
