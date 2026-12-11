<script setup>
import { computed, onMounted, ref } from "vue";
import { getVersion } from "@tauri-apps/api/app";
import { version as packageVersion } from "../../package.json";
import { isTauri } from "../lib/vaultClient.js";
import "./settingsHome.css";

const emit = defineEmits(["appearance", "lock"]);
const appVersion = ref(packageVersion);
const copyResult = ref("");
const notices = ref("");
const loadingNotices = ref(false);
const noticeError = ref(false);
const noticeLines = computed(() => notices.value ? notices.value.split("\n\n-----\n\n") : []);

const links = [
  { label: "Haven 官网", url: "https://37lur66wyyzfjjex5tg.traesite.cn/" },
  { label: "问题反馈", url: "https://github.com/xan-ok/haven/issues" },
];

onMounted(async () => {
  if (!isTauri()) return;
  try {
    appVersion.value = await getVersion();
  } catch {
    // The bundled application version also works when the native API is unavailable.
  }
});

async function loadNotices({ target }) {
  if (!target.open || notices.value || loadingNotices.value) return;
  loadingNotices.value = true;
  noticeError.value = false;
  try {
    const module = await import("../../docs/ios/THIRD-PARTY-NOTICES.txt?raw");
    notices.value = module.default;
  } catch {
    noticeError.value = true;
  } finally {
    loadingNotices.value = false;
  }
}

async function copyLink(link) {
  try {
    await navigator.clipboard.writeText(link.url);
    copyResult.value = `已复制${link.label}链接。`;
  } catch {
    copyResult.value = "无法自动复制。请长按下方网址并选择复制。";
  }
}
</script>

<template>
  <div class="ios-settings haven-aperture-screen">
    <section class="ios-settings__group" aria-labelledby="ios-settings-appearance">
      <h2 id="ios-settings-appearance">外观</h2>
      <button type="button" class="ios-settings__action" @click="emit('appearance')">
        <span>主题</span>
        <span class="ios-settings__meta">Ink / Paper <span aria-hidden="true">›</span></span>
      </button>
    </section>

    <section class="ios-settings__group" aria-labelledby="ios-settings-security">
      <h2 id="ios-settings-security">安全</h2>
      <button type="button" class="ios-settings__action" @click="emit('lock')">
        <span>锁定保险库</span>
        <span class="ios-settings__meta">已解锁 <span aria-hidden="true">›</span></span>
      </button>
      <details class="ios-settings__disclosure">
        <summary>主密码与自动锁定</summary>
        <p>主密码用于解锁保险库。请妥善保管，Haven 无法找回。进入后台或在前台闲置约五分钟后会自动锁定。</p>
      </details>
    </section>

    <section class="ios-settings__group" aria-labelledby="ios-settings-data">
      <h2 id="ios-settings-data">数据</h2>
      <slot name="data-actions" />
      <p class="ios-settings__caption">备份以加密归档保存。恢复会创建独立的保险库副本。</p>
    </section>

    <section class="ios-settings__group" aria-labelledby="ios-settings-help">
      <h2 id="ios-settings-help">帮助与支持</h2>
      <details class="ios-settings__disclosure">
        <summary>使用指南与故障排查</summary>
        <ul>
          <li>从相册或「文件」导入。导入会创建加密副本，原文件仍在来源位置。</li>
          <li>在设置里保存 <code>.havenbak</code> 归档。系统无法直接读取目标时，重新选中刚保存的归档完成验证。</li>
          <li>恢复时使用原保险库的主密码。归档可保留以便日后再次恢复。</li>
          <li>导出会生成普通文件。请在「文件」中管理导出副本，并检查保存目的地的同步设置。</li>
        </ul>
      </details>
      <details class="ios-settings__disclosure">
        <summary>官网与问题反馈</summary>
        <p>复制网址后可在浏览器打开。问题反馈是公开的，请移除文件名、路径、密码和其他个人信息。</p>
        <div v-for="link in links" :key="link.url" class="ios-settings__link">
          <button type="button" class="ios-settings__action" @click="copyLink(link)">
            复制{{ link.label }}链接
          </button>
          <code>{{ link.url }}</code>
        </div>
        <p v-if="copyResult" class="ios-settings__copy-result" role="status">{{ copyResult }}</p>
      </details>
    </section>

    <section class="ios-settings__group" aria-labelledby="ios-settings-about">
      <h2 id="ios-settings-about">关于 Haven</h2>
      <p class="ios-settings__about">Haven <span>版本 {{ appVersion }}</span></p>
      <p class="ios-settings__caption">Haven 是离线运行的本地加密文件保险库，可整理文件、预览常见格式，并保存加密备份。</p>
      <details class="ios-settings__disclosure">
        <summary>iOS 版本说明</summary>
        <p>Aperture 为照片时间轴、文件浏览和保险库入口提供 Ink 与 Paper 两套外观。设置集中提供校验、备份和恢复。</p>
      </details>
    </section>

    <section class="ios-settings__group" aria-labelledby="ios-settings-legal">
      <h2 id="ios-settings-legal">法律与隐私</h2>
      <details class="ios-settings__disclosure">
        <summary>隐私说明</summary>
        <p>正式版在设备上处理文件和保险库设置。Haven 没有账号、遥测或后台同步。相册和「文件」通过系统选择器提供你选择的项目。</p>
        <p>Office 预览会创建受 iOS 文件保护的临时副本。Haven 在关闭预览、离开前台或锁定时清理副本，下次启动也会清理可能残留的预览文件。</p>
        <p>用户选定的文件提供方可能自行同步归档或导出副本。导入来源、已保存备份和导出文件由用户单独管理。</p>
      </details>
      <details class="ios-settings__disclosure">
        <summary>使用须知</summary>
        <p>请确认有权保存和导出所选材料，并保留加密备份。保险库内删除无法通过 Haven 撤销，也无法保证清除系统或其他位置的副本。</p>
      </details>
      <details class="ios-settings__disclosure" @toggle="loadNotices">
        <summary>第三方开源许可</summary>
        <p v-if="loadingNotices" role="status">正在载入许可…</p>
        <p v-if="noticeError" role="alert">许可载入失败。请关闭此项后重新打开。</p>
        <pre v-for="(notice, i) in noticeLines" :key="i" class="ios-settings__notices">{{ notice }}</pre>
      </details>
    </section>
  </div>
</template>
