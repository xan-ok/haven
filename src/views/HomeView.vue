<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { NButton, useMessage } from "naive-ui";
import CreateVaultPanel from "../components/CreateVaultPanel.vue";
import UnlockPanel from "../components/UnlockPanel.vue";
import VaultPanel from "../components/VaultPanel.vue";
import ThemeCenter from "../theme/ThemeCenter.vue";
import IosTabBar from "../ios/IosTabBar.vue";
import VaultEntryMark from "../ios/VaultEntryMark.vue";
import {
  createIosNavigation,
  isRecoverySurfaceReady,
  showIosNavigation,
} from "../lib/iosWorkspace.js";
import {
  chooseDirectory,
  dismissMobilePrivacyCover,
  getPlatformInfo,
  getVaultStatus,
  mobilePrivacyGeneration,
  isTauri,
  lockVault,
  normalizeError,
  onMobileResumed,
  openVault,
} from "../lib/vaultClient.js";

const AUTO_LOCK_MS = 5 * 60 * 1000;
const IDLE_CHECK_MS = 15 * 1000;
const UNAVAILABLE_CODES = new Set([
  "VAULT_NOT_FOUND",
  "METADATA_MISSING",
  "METADATA_INVALID",
  "UNSUPPORTED_VERSION",
]);
const ACTIVITY_EVENTS = ["mousedown", "mousemove", "keydown", "wheel", "touchstart"];

const message = useMessage();
const props = defineProps({ ios: Boolean });

const view = ref("loading");
const status = ref(null);
const unavailableMessage = ref("");
const opening = ref(false);
const themeCenterOpen = ref(false);
const mobile = ref(false);
const recoveryView = ref(null);
const contentView = ref(null);
const navigation = createIosNavigation();
const iosTab = ref(navigation.reset());
const immersive = ref(false);
// 移动端进入后台时立即锁定并盖上遮罩，避免任务切换预览暴露保险库内容。
const privacyCover = ref(false);
const showTabs = computed(() =>
  props.ios && showIosNavigation(view.value, privacyCover.value, immersive.value || themeCenterOpen.value),
);
const entryScreen = computed(() => props.ios && ["uninitialized", "locked", "unavailable"].includes(view.value));
const entryKeyboard = ref(null);
const entryViewport = computed(() => entryKeyboard.value ? {
  "--entry-visible-height": `${entryKeyboard.value.height}px`,
  "--entry-visible-top": `${entryKeyboard.value.top}px`,
} : undefined);

function updateEntryViewport() {
  const viewport = window.visualViewport;
  const passwordPage = view.value === "locked" || view.value === "creating";
  if (!viewport || !passwordPage || viewport.scale !== 1) {
    entryKeyboard.value = null;
    return;
  }
  const layoutHeight = recoveryView.value?.parentElement?.clientHeight ?? document.documentElement.clientHeight;
  // Use the full visible viewport once, including any pan WebKit applies to show the field.
  entryKeyboard.value = Math.max(layoutHeight, window.innerHeight) - viewport.height > 1
    ? { height: Math.floor(viewport.height), top: Math.max(0, viewport.offsetTop) }
    : null;
}

async function handleUnlocked(next) {
  applyStatus(next);
  if (!props.ios || next.state !== "unlocked") return;
  await nextTick();
  if (view.value !== "unlocked" || privacyCover.value) return;
  const heading = contentView.value?.querySelector("#vault-title");
  heading?.focus({ preventScroll: true });
  message.success("已解锁");
}

const apertureScreen = computed(() =>
  props.ios && view.value === "unlocked" && iosTab.value !== "settings"
);

async function selectIosTab(tab) {
  if (!showTabs.value) return;
  const target = navigation.select(tab, contentView.value?.scrollTop ?? 0);
  if (!target) return;
  iosTab.value = target.tab;
  await nextTick();
  if (target.tab === "settings" && showTabs.value && iosTab.value === target.tab && contentView.value) {
    contentView.value.scrollTop = target.offset;
  }
}

watch(view, (next, previous) => {
  if (!props.ios || next === previous) return;
  if (previous === "unlocked") themeCenterOpen.value = false;
  updateEntryViewport();
  iosTab.value = navigation.reset();
  immersive.value = false;
  if (contentView.value) contentView.value.scrollTop = 0;
}, { flush: "sync" });

const vaultName = computed(() => status.value?.vaultName || "我的保险库");
const vaultPath = computed(() => status.value?.vaultPath || "");

let idleTimer = null;
let lastActivity = Date.now();
let lifecycleGeneration = 0;
let unlistenMobileResume = null;
let resumeRetryTimer = null;
let disposed = false;
// getRandomValues is available on WebKit's custom app scheme.
const privacyPageId = isTauri()
  ? Array.from(globalThis.crypto.getRandomValues(new Uint8Array(16)), (byte) =>
      byte.toString(16).padStart(2, "0"),
    ).join("")
  : null;

function resetIdle() {
  lastActivity = Date.now();
}

function onActivity() {
  if (view.value === "unlocked") resetIdle();
}

function applyStatus(next) {
  status.value = next;
  if (!next) {
    view.value = "loading";
    return;
  }
  if (next.state === "unlocked") {
    view.value = "unlocked";
  } else if (next.state === "locked") {
    view.value = "locked";
  } else if (next.state === "unavailable") {
    unavailableMessage.value = next.message || "找不到你的保险库。";
    view.value = "unavailable";
  } else {
    view.value = "uninitialized";
  }
  if (next.message && next.state !== "unavailable") message.info(next.message);
  resetIdle();
}

function showUnavailable(text) {
  unavailableMessage.value = text || "找不到你的保险库。";
  view.value = "unavailable";
}

async function refreshStatus() {
  if (!isTauri()) {
    view.value = "unsupported";
    return;
  }
  try {
    applyStatus(await getVaultStatus());
  } catch {
    showUnavailable("无法读取保险库状态，请重新启动 Haven。");
  }
}

function scheduleMobileForegroundRetry(generation, retries) {
  // 旧流程不得占用当前流程唯一的重试定时器。
  if (!retries || generation !== lifecycleGeneration || resumeRetryTimer !== null) return;
  resumeRetryTimer = window.setTimeout(() => {
    resumeRetryTimer = null;
    if (generation === lifecycleGeneration) {
      void handleMobileForeground(false, retries - 1);
    }
  }, 300);
}

/** 前台恢复：以原生生命周期决定的状态刷新界面，再校验代际并移除原生遮罩。 */
async function handleMobileForeground(nativeEvent = false, retries = 3) {
  if (disposed) return;
  // 原生事件本身就是移动平台证据，不受平台信息探测失败影响。
  if (nativeEvent) mobile.value = true;
  if (!mobile.value || !isTauri()) return;
  if (resumeRetryTimer !== null) {
    window.clearTimeout(resumeRetryTimer);
    resumeRetryTimer = null;
  }
  const generation = ++lifecycleGeneration;
  let resumeGeneration = 0;
  try {
    resumeGeneration = await mobilePrivacyGeneration(privacyPageId);
    if (generation !== lifecycleGeneration) {
      return;
    }
    if (!(resumeGeneration > 0)) {
      if (document.visibilityState !== "hidden") privacyCover.value = false;
      return;
    }
    const currentStatus = await getVaultStatus();
    if (generation !== lifecycleGeneration) {
      return;
    }
    applyStatus(currentStatus);
    const renderedView = view.value;
    privacyCover.value = true;
    await nextTick();
    // An active iOS Scene can still report a hidden document behind its native cover.
    // A committed DOM and layout are actionable here even if WebKit suspends rAF.
    // Native checks the ticket/Scene/Session again before revealing the web cover.
    if (
      generation !== lifecycleGeneration ||
      !isRecoverySurfaceReady(recoveryView.value, renderedView)
    ) {
      return;
    }
    const removed = await dismissMobilePrivacyCover(
      resumeGeneration, currentStatus.state, privacyPageId,
    );
    if (removed && generation === lifecycleGeneration) privacyCover.value = false;
    if (!removed) scheduleMobileForegroundRetry(generation, retries);
  } catch {
    // 每次重试从原生重新获取当前页面的恢复凭据，再重新验证界面。
    if (resumeGeneration > 0) {
      scheduleMobileForegroundRetry(generation, retries);
    }
  }
}

/**
 * 移动端生命周期保护：
 * - 原生宿主 Scene 的后台事件登记锁定义务
 * - 这里只做遮罩，避免 iOS 系统 modal（PHPicker、来电等）触发误锁
 */
async function handleVisibilityChange() {
  if (!mobile.value || !isTauri()) return;
  if (document.visibilityState === "hidden") {
    // 仅显示隐私遮罩防系统快照，不锁定主密钥。
    // 原生 enter_background_native() 负责真正 lock。
    privacyCover.value = true;
    return;
  }
  await handleMobileForeground();
}

function handleForegroundFocus() {
  if (document.visibilityState === "visible") void handleMobileForeground();
}

async function handleOpenExisting() {
  if (!isTauri() || opening.value) return;
  opening.value = true;
  try {
    const dir = await chooseDirectory("选择已有保险库目录（其中包含 vault.json）");
    if (!dir) return;
    const next = await openVault(dir);
    applyStatus(next);
    if (next.state === "locked") {
      message.success("已打开保险库，请输入主密码。");
    }
  } catch (err) {
    const normalized = normalizeError(err);
    if (UNAVAILABLE_CODES.has(normalized.code)) {
      showUnavailable(normalized.message);
    } else {
      message.error(normalized.message);
    }
  } finally {
    opening.value = false;
  }
}

function startCreate() {
  view.value = "creating";
}

function handleCreated(next) {
  applyStatus(next);
  message.success("保险库已创建并解锁。");
}

function handleCancelCreate() {
  refreshStatus();
}

async function handleLock() {
  try {
    applyStatus(await lockVault());
    message.info("保险库已锁定。");
  } catch (err) {
    message.error(normalizeError(err).message);
  }
}

/**
 * 后端因磁盘不可用已清空主密钥，这里只从后端读取真实状态并同步界面，
 * 不在前端伪造锁定。
 */
async function handleDisconnected() {
  try {
    applyStatus(await getVaultStatus());
  } catch {
    showUnavailable("无法读取保险库状态，请重新启动 Haven。");
  }
}

/** FR-47：锁定屏恢复完成后，复用现有打开流程切换到恢复后的保险库。 */
function handleRestoredOpened(next) {
  applyStatus(next);
  if (next?.state === "locked") {
    message.success("已打开恢复后的保险库，请输入该备份所属保险库的主密码。");
  }
}

async function checkIdle() {
  if (view.value !== "unlocked") return;
  if (Date.now() - lastActivity < AUTO_LOCK_MS) return;
  try {
    applyStatus(await lockVault());
    message.info("长时间未操作，保险库已自动锁定。");
  } catch {
    // 自动锁定失败时保留当前界面，用户仍可手动锁定。
  }
}

onMounted(async () => {
  if (props.ios) {
    window.visualViewport?.addEventListener("resize", updateEntryViewport);
    window.visualViewport?.addEventListener("scroll", updateEntryViewport);
    window.addEventListener("resize", updateEntryViewport);
  }
  ACTIVITY_EVENTS.forEach((name) =>
    window.addEventListener(name, onActivity, { passive: true })
  );
  idleTimer = window.setInterval(checkIdle, IDLE_CHECK_MS);
  document.addEventListener("visibilitychange", handleVisibilityChange);
  window.addEventListener("focus", handleForegroundFocus);
  // 移动端无法选择外部目录，隐藏「打开已有保险库 / 重新选择位置」。
  const platformInfo = await getPlatformInfo();
  if (disposed) return;
  mobile.value = mobile.value || Boolean(platformInfo.mobile);
  await refreshStatus();
  if (disposed) return;
  const stop = await onMobileResumed(() => {
    void handleMobileForeground(true);
  });
  if (disposed) {
    stop();
    return;
  }
  unlistenMobileResume = stop;
  // 初始化期间若已经完成前后台切换，也通过当前代际做一次恢复补偿。
  if (mobile.value) await handleMobileForeground();
});

onBeforeUnmount(() => {
  window.visualViewport?.removeEventListener("resize", updateEntryViewport);
  window.visualViewport?.removeEventListener("scroll", updateEntryViewport);
  window.removeEventListener("resize", updateEntryViewport);
  disposed = true;
  lifecycleGeneration += 1;
  ACTIVITY_EVENTS.forEach((name) => window.removeEventListener(name, onActivity));
  document.removeEventListener("visibilitychange", handleVisibilityChange);
  window.removeEventListener("focus", handleForegroundFocus);
  if (typeof unlistenMobileResume === "function") unlistenMobileResume();
  unlistenMobileResume = null;
  if (resumeRetryTimer !== null) window.clearTimeout(resumeRetryTimer);
  resumeRetryTimer = null;
  if (idleTimer !== null) window.clearInterval(idleTimer);
});
</script>

<template>
  <main ref="recoveryView" class="haven-screen"
    :class="{ 'haven-aperture-screen': apertureScreen, 'haven-entry-screen': entryScreen, 'haven-entry-screen--keyboard': entryKeyboard, 'haven-entry-screen--creating': ios && view === 'creating' }"
    :style="entryViewport"
    :data-vault-view="view">
    <div v-if="privacyCover" class="haven-privacy-cover" aria-hidden="true">
      <div class="haven-privacy-cover__inner">
        <div class="haven-mark" aria-hidden="true">
          <svg viewBox="0 0 48 48" fill="none">
            <rect x="6" y="6" width="36" height="36" rx="9" fill="currentColor" opacity="0.12" />
            <path
              d="M24 12c-5.5 0-9.5 3.7-9.5 8.5V31c0 3.6 2.8 5.7 5.7 5.7h7.6c2.9 0 5.7-2.1 5.7-5.7V20.5C33.5 15.7 29.5 12 24 12Z"
              fill="currentColor"
            />
            <rect x="20.5" y="23.5" width="7" height="8.5" rx="1.6" fill="#fff" />
            <circle cx="24" cy="20.5" r="2.4" fill="#fff" />
          </svg>
        </div>
        <p class="haven-privacy-cover__title">已锁定</p>
        <p class="haven-privacy-cover__hint">进入 Haven 需要重新输入主密码</p>
      </div>
    </div>
    <button
      v-if="view !== 'unlocked'"
      type="button"
      class="haven-appearance"
      @click="themeCenterOpen = true"
    >
      <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M12 3a9 9 0 1 0 0 18c1.2 0 2-.8 2-1.8 0-.8-.5-1.3-.5-2.1 0-.9.7-1.6 1.7-1.6H17a4 4 0 0 0 4-4C21 6.7 17 3 12 3Z"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linejoin="round"
        />
        <circle cx="8" cy="9.5" r="1.2" fill="currentColor" />
        <circle cx="12" cy="7.5" r="1.2" fill="currentColor" />
        <circle cx="16" cy="9.5" r="1.2" fill="currentColor" />
      </svg>
      外观
    </button>

    <div ref="contentView" class="haven-screen__content">
    <section v-if="view === 'loading'" class="haven-card">
      <p class="haven-quiet">正在检查保险库…</p>
    </section>

    <section v-else-if="view === 'unsupported'" class="haven-card" aria-labelledby="browser-title">
      <div class="haven-mark" aria-hidden="true">
        <svg viewBox="0 0 48 48" fill="none">
          <path
            d="M12 41V22a12 12 0 0 1 24 0v19"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
          />
          <path
            d="M24 41V26"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            opacity="0.38"
          />
        </svg>
      </div>
      <h1 id="browser-title" class="haven-title">Haven</h1>
      <p class="haven-quiet" style="margin-top: 18px">
        当前是浏览器预览，无法访问本地保险库。
        <br />
        请通过桌面应用运行 Haven 后再创建或解锁保险库。
      </p>
    </section>

    <CreateVaultPanel
      v-else-if="view === 'creating'"
      :ios="ios"
      @created="handleCreated"
      @cancel="handleCancelCreate"
    />

    <UnlockPanel
      v-else-if="view === 'locked'"
      :vault-name="vaultName"
      :vault-path="vaultPath"
      :ios="ios"
      @unlocked="handleUnlocked"
      @unavailable="showUnavailable"
      @relocate="handleOpenExisting"
      @opened="handleRestoredOpened"
    />

    <VaultPanel
      v-else-if="view === 'unlocked'"
      :vault-name="vaultName"
      :vault-path="vaultPath"
      :ios-tab="ios ? iosTab : ''"
      @lock="handleLock"
      @disconnected="handleDisconnected"
      @appearance="themeCenterOpen = true"
      @opened="handleRestoredOpened"
      @immersive="immersive = $event"
    />

    <section
      v-else-if="view === 'unavailable'"
      class="haven-card"
      aria-labelledby="unavailable-title"
    >
      <p class="haven-eyebrow">保险库不可用</p>
      <h1 id="unavailable-title" class="haven-section-title">找不到你的保险库</h1>
      <p class="haven-lead">{{ unavailableMessage }}</p>
      <p v-if="vaultPath" class="haven-path">{{ vaultPath }}</p>
      <p class="haven-help" style="margin-top: 14px">
        如果保险库位于外置磁盘，请先连接磁盘再重试。Haven 不会自动创建新的保险库替代原位置；
        如果原数据已丢失，可以创建一个新的保险库。
      </p>
      <div class="haven-actions">
        <div class="haven-actions__row">
          <n-button type="primary" size="large" @click="startCreate">创建新保险库</n-button>
          <n-button
            v-if="!mobile"
            quaternary
            size="large"
            :loading="opening"
            @click="handleOpenExisting"
          >
            重新选择位置
          </n-button>
          <n-button size="large" @click="refreshStatus">重试</n-button>
        </div>
      </div>
    </section>

    <section v-else-if="ios" class="vault-entry vault-entry--welcome" aria-labelledby="haven-title">
      <div class="vault-entry-welcome__hero">
        <VaultEntryMark />
        <div>
          <h1 id="haven-title">你的文件，只属于你。</h1>
          <p lang="en">A Private World, Beautifully Ordered.</p>
        </div>
      </div>
      <dl class="vault-entry-welcome__principles">
        <div><dt>本地加密</dt><dd>用主密码保护你的照片和文件。</dd></div>
        <div><dt>离线可用</dt><dd>浏览、整理和预览，无需联网。</dd></div>
        <div><dt>私密存储</dt><dd>保险库保存在这台设备上。</dd></div>
      </dl>
      <div class="vault-entry-welcome__actions">
        <button type="button" class="vault-entry-primary" @click="startCreate">创建保险库</button>
      </div>
    </section>

    <section v-else class="haven-card" aria-labelledby="haven-title">
      <div class="haven-mark" aria-hidden="true">
        <svg viewBox="0 0 48 48" fill="none">
          <path
            d="M12 41V22a12 12 0 0 1 24 0v19"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
          />
          <path
            d="M24 41V26"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            opacity="0.38"
          />
        </svg>
      </div>

      <h1 id="haven-title" class="haven-title">Haven</h1>
      <p class="haven-tagline">你的文件，只属于你。</p>
      <p class="haven-intro">
        把不想被随手看到的照片和文件，收进一个只有你能打开的地方。
        <br />
        数据保存在本机，不上传，不同步，无需联网。
      </p>

      <div class="haven-actions">
        <div class="haven-actions__row">
          <n-button type="primary" size="large" @click="startCreate">创建保险库</n-button>
          <n-button
            v-if="!mobile"
            size="large"
            quaternary
            :loading="opening"
            @click="handleOpenExisting"
          >
            打开已有保险库
          </n-button>
        </div>
        <p class="haven-hint">忘记主密码将无法恢复，请把密码记在心里或安全的地方。</p>
      </div>
    </section>

    <footer v-if="view !== 'unlocked' && !entryScreen" class="haven-footer">
      <span>v0.1.3</span>
      <span class="haven-dot" aria-hidden="true">·</span>
      <span>数据保存在本机</span>
      <span class="haven-dot" aria-hidden="true">·</span>
      <span>无需联网</span>
    </footer>
    </div>

    <div v-if="ios" v-show="showTabs && apertureScreen" id="ios-task-dock"></div>
    <IosTabBar v-if="showTabs" :active="iosTab" @select="selectIosTab" />
    <ThemeCenter v-model:show="themeCenterOpen" :ios="ios" />
  </main>
</template>
