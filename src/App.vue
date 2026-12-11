<script setup>
import { computed, ref, watch } from "vue";
import { NConfigProvider, NMessageProvider, darkTheme, dateZhCN, zhCN } from "naive-ui";
import HomeView from "./views/HomeView.vue";
import IosShell from "./ios/IosShell.vue";
import { iosThemeOverrides } from "./ios/appearance.js";
import { isIosPlatform } from "./lib/iosWorkspace.js";
import { getPlatformInfo, isTauri } from "./lib/vaultClient.js";
import { activeTheme, applyTheme, initTheme, isDarkTheme, naiveOverrides } from "./theme/manager.js";
import { DEFAULT_THEME_ID } from "./theme/presets.js";

initTheme();
const platform = ref(isTauri() ? null : { os: "web" });
if (isTauri()) void getPlatformInfo().then((info) => { platform.value = info; });
const ios = computed(() => isIosPlatform(platform.value));
const iosDefault = computed(() => ios.value && activeTheme.value.id !== "snow");
watch([ios, activeTheme], ([mobile, theme]) => {
  if (mobile && theme.id !== DEFAULT_THEME_ID && theme.id !== "snow") {
    void applyTheme(DEFAULT_THEME_ID).catch(() => {});
  }
});
const messageContainerStyle = computed(() =>
  ios.value ? { top: "calc(env(safe-area-inset-top, 0px) + 12px)" } : undefined,
);
</script>

<template>
  <n-config-provider
    :theme="iosDefault || isDarkTheme ? darkTheme : null"
    :theme-overrides="iosDefault ? iosThemeOverrides : naiveOverrides"
    :locale="zhCN"
    :date-locale="dateZhCN"
  >
    <n-message-provider :container-style="messageContainerStyle">
      <IosShell v-if="ios" :dark-default="iosDefault" />
      <HomeView v-else-if="platform" />
    </n-message-provider>
  </n-config-provider>
</template>
