<script setup>
import { computed, ref } from "vue";
import { NConfigProvider, NMessageProvider, darkTheme, dateZhCN, zhCN } from "naive-ui";
import HomeView from "./views/HomeView.vue";
import IosShell from "./ios/IosShell.vue";
import { iosThemeOverrides } from "./ios/appearance.js";
import { isIosPlatform } from "./lib/iosWorkspace.js";
import { getPlatformInfo, isTauri } from "./lib/vaultClient.js";
import { activeTheme, initTheme, isDarkTheme, naiveOverrides } from "./theme/manager.js";
import { DEFAULT_THEME_ID } from "./theme/presets.js";

initTheme();
const platform = ref(isTauri() ? null : { os: "web" });
if (isTauri()) void getPlatformInfo().then((info) => { platform.value = info; });
const ios = computed(() => isIosPlatform(platform.value));
const iosDefault = computed(() => ios.value && activeTheme.value.id === DEFAULT_THEME_ID);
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
