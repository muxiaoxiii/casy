<script setup lang="ts">
import { Cpu, Lock, Document, Connection } from '../../../shared/icons'
import { ref } from 'vue'

import { version as appVersion } from '../../../../package.json'
const dbStatus = ref('SQLite (Local Encrypted)')
const rustCoreStatus = ref('Running (Tauri v2 Core)')
// 修前这里还有一行 `const buildTime = '2026.09.23 · 主题、备份与日历修订'`，
// 声明之后模板里没有任何一处读它——一份会随时间变成谎言的死变量。

// 「关于」页原来每次挂载都调一次 backup.list()，把结果写进 dbInfo 就再也没有
// 第二处读它——模板里既没有备份数量，也没有刷新按钮，连 loading 都没绑。
// 一次纯浪费的 IPC + 备份目录扫描，还顺手把失败吞进 console.warn。直接删掉。
</script>

<template>
  <div class="about-settings-wrap">
    <!-- 头部品牌卡片 -->
    <div class="about-hero-card">
      <div class="brand-logo-badge">
        <div class="brand-grid-icon">
          <span class="grid-cell" />
          <span class="grid-cell" />
          <span class="grid-cell" />
          <span class="grid-cell" />
        </div>
      </div>
      <div class="brand-text-block ui-col ui-col--tight">
        <h2 class="app-name">Casy Workspace</h2>
        <p class="app-tagline">专为专业律师打造的本地优先 (Local-First) 智能诉讼管理与文书工作台</p>
        <div class="version-badges ui-row">
          <span class="badge-version">v{{ appVersion }}</span>
          <!-- 修前这里写死 "0.1.3 生产验证修订版"，紧挨着左边那个动态的
               v{{ appVersion }}。两个版本号并排出现，用户没有理由不认为
               其中一个是坏的（事实上 package.json 已经是 0.1.3-beta.1，
               写死的那个从某一次发版起就停止更新了）。状态徽标只承担状态。 -->
          <span class="badge-status">
            <span class="status-dot"></span>
            生产验证修订版
          </span>
        </div>
      </div>
    </div>

    <!-- 系统与底层架构卡片 -->
    <div class="about-section ui-col">
      <h3 class="section-heading">系统架构与存储引擎</h3>
      <div class="arch-grid ui-grid">
        <div class="arch-card">
          <div class="arch-icon"><Lock /></div>
          <div class="arch-content ui-col">
            <span class="arch-title">数据底座</span>
            <strong class="arch-val">{{ dbStatus }}</strong>
            <p class="arch-desc">所有案件、证据、任务与文书均存放于本地数据库，绝不擅自上传云端。</p>
          </div>
        </div>

        <div class="arch-card">
          <div class="arch-icon"><Cpu /></div>
          <div class="arch-content ui-col">
            <span class="arch-title">核心驱动</span>
            <strong class="arch-val">{{ rustCoreStatus }}</strong>
            <p class="arch-desc">基于 Rust 高性能并发引擎，毫秒级检索全文与期限计算，丝滑稳定。</p>
          </div>
        </div>

        <div class="arch-card">
          <div class="arch-icon"><Connection /></div>
          <div class="arch-content ui-col">
            <span class="arch-title">开放连接</span>
            <strong class="arch-val">WebDAV / CalDAV / SMTP</strong>
            <p class="arch-desc">支持自由同步至个人私有云盘及本地系统日历，拥有完全的数据主权。</p>
          </div>
        </div>

        <div class="arch-card">
          <div class="arch-icon"><Document /></div>
          <div class="arch-content ui-col">
            <span class="arch-title">文书与知识引擎</span>
            <strong class="arch-val">Notion-Style Block Flow</strong>
            <p class="arch-desc">模块化富文本块编辑 + 专属智库双链穿插，支持 Word 文档一键导出。</p>
          </div>
        </div>
      </div>
    </div>

    <!-- 隐私与免责声明 -->
    <div class="about-section ui-col">
      <h3 class="section-heading">免责声明与安全准则</h3>
      <div class="disclaimer-box">
        <p>1. <strong>隐私保证</strong>：Casy 为独立客户端软件。除非您主动在设置中配置第三方大模型 API 或 WebDAV 账号，否则本软件不会向任何外部服务器发送您的案卷数据。</p>
        <p>2. <strong>AI 辅助提示</strong>：AI 生成的质证提纲、法律备忘录与文书片段仅供参考，执业律师应对所有对外签署或提交法院的文件进行严格的专业复核。</p>
        <p>3. <strong>诉讼时效注意</strong>：系统内的期限倒计时基于法定工作日及您设定的规则计算，重要绝限请结合法院正式传票或裁定书核对。</p>
      </div>
    </div>
  </div>
</template>

<style scoped>
.about-settings-wrap {
  display: flex;
  flex-direction: column;
  gap: 24px;
  max-width: 820px;
}

.about-hero-card {
  display: flex;
  align-items: center;
  gap: 20px;
  padding: 24px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-xl);
  box-shadow: var(--shadow-sm);
}

.brand-logo-badge {
  width: 64px;
  height: 64px;
  border-radius: 16px;
  background: var(--c-primary);
  display: grid;
  place-content: center;
  flex-shrink: 0;
  /* 修前 0 8px 24px rgba(36,68,129,.25)：36,68,129 正是石墨蓝主题的
     --c-primary。换成日光深色或黄宣纸，这圈品牌光晕依旧是海军蓝，
     与徽标本身的底色（var(--c-primary)）脱节。 */
  box-shadow: var(--shadow-lg);
}

.brand-grid-icon {
  display: grid;
  grid-template-columns: repeat(2, 12px);
  grid-template-rows: repeat(2, 12px);
  gap: 6px;
}

.grid-cell {
  width: 12px;
  height: 12px;
  border: 2.5px solid var(--c-primary-contrast);
  border-radius: 2px;
}

.brand-text-block {
  gap: 4px;
}

.app-name {
  font-size: 22px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
  letter-spacing: -0.5px;
}

.app-tagline {
  font-size: 13px;
  color: var(--c-text-secondary);
  margin: 0 0 6px;
  line-height: 1.5;
}

.version-badges {
  gap: 8px;
}

.badge-version {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  padding: 2px 8px;
  border-radius: 4px;
  background: var(--c-bg-subtle);
  color: var(--c-text);
  border: 1px solid var(--c-border);
}

.badge-status {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11.5px;
  color: var(--status-success);
  padding: 2px 8px;
  border-radius: 4px;
  background: var(--bg-success-weak);
  font-weight: 500;
}

.status-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--status-success);
}

.about-section {
  gap: 12px;
}

.section-heading {
  font-size: 14px;
  font-weight: 700;
  color: var(--c-text-heading);
  margin: 0;
}

.arch-grid {
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
}

.arch-card {
  display: flex;
  gap: 14px;
  padding: 16px;
  background: var(--c-bg-card);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  box-shadow: var(--shadow-sm);
}

.arch-icon {
  width: 36px;
  height: 36px;
  border-radius: 8px;
  background: var(--c-primary-light);
  color: var(--c-primary);
  display: grid;
  place-items: center;
  font-size: 18px;
  flex-shrink: 0;
}

.arch-content {
  gap: 2px;
}

.arch-title {
  font-size: 11px;
  color: var(--slate-gray-light);
  text-transform: uppercase;
  font-weight: 600;
  letter-spacing: 0.5px;
}

.arch-val {
  font-size: 13.5px;
  color: var(--c-text-heading);
}

.arch-desc {
  font-size: 12px;
  color: var(--c-text-secondary);
  line-height: 1.45;
  margin: 4px 0 0;
}

.disclaimer-box {
  padding: 16px 20px;
  background: var(--c-bg-subtle);
  border: 1px solid var(--c-border);
  border-radius: var(--c-radius-lg);
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 12.5px;
  color: var(--c-text-secondary);
  line-height: 1.6;
}

.disclaimer-box p {
  margin: 0;
}

.disclaimer-box strong {
  color: var(--c-text-heading);
}
</style>
