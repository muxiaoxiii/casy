<script setup>
import { ref, onMounted, computed } from 'vue'
import { useSettingsStore } from '../../../stores/settings'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage, ElMessageBox } from 'element-plus'
import EmptyState from '../../../shared/components/EmptyState.vue'
import { isUserDismissed } from '../../../shared/composables/useConfirmAction'
import { describeFeishuReport } from '../feishuReport'

// 后端 get_sync_status 的 connection_state 取值（sync/mod.rs）：
// unconfigured / unknown / connected / failed。
const WEBDAV_STATE_TEXT = {
  unconfigured: '未配置',
  unknown: '尚未检测',
  connected: '最近检测成功',
  failed: '最近检测失败',
}

// 同步状态
const syncStatus = ref({
  webdav: { connected: false, configured: false, state: '', lastSync: null, lastCheckedAt: null, error: null },
  feishu: { configured: false, lastPullAt: null, lastPushAt: null },
})
const loading = ref(false)
const loadError = ref('')
const feishuInfoError = ref('')

const settings = useSettingsStore()
// WebDAV 表单直接读写设置 store。原来这里存的是 setup 时的一次性快照：
// 用户在「设置」里改了地址再回来，这个页面还拿旧地址去测连接；而这个页面
// 又没有保存入口，于是「测试连接：连接成功」和卡片头上的「未配置」会同时
// 出现——用户不知道该信哪个。现在与 WebDAVSettings 共用同一份 store。
const webdavTesting = ref(false)
const webdavTestResult = ref(null)
const webdavTestOk = ref(false)
const webdavSyncing = ref(false)
const webdavSaving = ref(false)
const webdavBusy = computed(() => webdavSyncing.value || webdavTesting.value || webdavSaving.value)
const webdavStateText = computed(() => {
  const webdav = syncStatus.value.webdav
  return WEBDAV_STATE_TEXT[webdav.state] || (webdav.connected ? '最近检测成功' : webdav.configured ? '尚未检测' : '未配置')
})

// 冲突状态
const conflictState = ref({
  show: false,
  localEtag: null,
  remoteEtag: null,
  resolving: false,
  error: '',
})

// 飞书同步。共用一个 in-flight 闩：拉取和推送打的是同一个表，并发跑会让
// 两边的计数互相覆盖，用户看到"推送 0 条"其实是拉取刚把记录改过。
const feishuPulling = ref(false)
const feishuPushing = ref(false)
const feishuBusy = computed(() => feishuPulling.value || feishuPushing.value)
const feishuSyncInfo = ref({
  configured: false,
  lastPullAt: null,
  lastPushAt: null,
  lastPullCount: null,
  lastPushCount: null,
  appToken: null,
  tableId: null,
})
const feishuReportError = ref('')

async function loadSyncStatus() {
  loading.value = true
  loadError.value = ''
  const result = await casyContext.sync.status()
  if (result.ok && result.data) {
    syncStatus.value.webdav = {
      connected: result.data.webdavConnected,
      configured: result.data.configured,
      state: result.data.connectionState,
      lastSync: result.data.lastSyncAt,
      lastCheckedAt: result.data.lastCheckedAt,
      error: result.data.lastError,
    }
  } else loadError.value = result.error || '同步状态加载失败'
  loading.value = false
}

async function loadFeishuSyncInfo() {
  const result = await casyContext.sync.feishuSyncInfo()
  if (result.ok) {
    feishuSyncInfo.value = result.data
    feishuInfoError.value = ''
  } else feishuInfoError.value = result.error || '飞书同步信息读取失败'
}

// 保存 WebDAV 配置（与「设置 → WebDAV」同一条 save 路径）
async function saveWebdavConfig() {
  if (webdavBusy.value) return
  if (!settings.webdavUrl.trim() || !settings.webdavUsername.trim()) {
    ElMessage.warning('请填写 WebDAV 地址和用户名')
    return
  }
  webdavSaving.value = true
  try {
    const result = await settings.save(['webdavUrl', 'webdavUsername', 'webdavPassword', 'webdavAutoSync'])
    if (result.ok) {
      ElMessage.success('WebDAV 配置已保存')
      await loadSyncStatus()
    } else ElMessage.error(result.error || '保存失败')
  } catch (error) {
    ElMessage.error(String(error))
  } finally {
    webdavSaving.value = false
  }
}

// WebDAV 测试连接
async function testWebdav() {
  if (webdavBusy.value) return
  if (!settings.webdavUrl.trim()) {
    ElMessage.warning('请填写 WebDAV 地址')
    return
  }
  webdavTesting.value = true
  webdavTestResult.value = null
  try {
    const result = await casyContext.sync.testWebdav(
      settings.webdavUrl.trim(),
      settings.webdavUsername.trim(),
      settings.webdavPassword
    )
    // 后端把结果写进了 webdav_connection_state，测完必须重读：
    // 否则卡片头那个状态标签永远是进入页面时的旧值。
    await loadSyncStatus()
    if (result.ok) {
      webdavTestOk.value = true
      webdavTestResult.value = result.data || '连接成功'
      ElMessage.success(webdavTestResult.value)
    } else {
      // 修前失败分支只弹一次 toast，webdavTestResult 一直是 null
      // （进来时被 :121 清成 null，只有成功分支会赋值）。
      // 于是模板上 `:type="webdavTestResult ? (webdavTestOk ? 'success' : 'danger') : 'default'"`
      // 求值为 'default'、`{{ webdavTestResult || '测试连接' }}` 显示"测试连接"——
      // 密码输错或地址 404 之后，这个按钮看起来和点之前一模一样，
      // webdavTestOk=false 这个赋值成了永远读不到的写。
      webdavTestOk.value = false
      webdavTestResult.value = result.error || '连接失败'
      ElMessage.error(webdavTestResult.value)
    }
  } catch (error) {
    webdavTestOk.value = false
    webdavTestResult.value = String(error) || '连接失败'
    ElMessage.error(webdavTestResult.value)
  } finally {
    webdavTesting.value = false
  }
}

// WebDAV 同步检查
async function checkWebdavSync() {
  if (webdavBusy.value) return
  if (!settings.webdavUrl.trim()) {
    ElMessage.warning('请填写 WebDAV 地址')
    return
  }
  webdavSyncing.value = true
  try {
    const result = await casyContext.sync.startupSync(
      settings.webdavUrl.trim(),
      settings.webdavUsername.trim(),
      settings.webdavPassword
    )

    if (!result.ok || !result.data) {
      ElMessage.error(result.error || '同步检查失败')
      await loadSyncStatus()
      return
    }

    const data = result.data
    if (data.conflict) {
      // 显示冲突解决器
      conflictState.value = {
        show: true,
        localEtag: data.localEtag,
        remoteEtag: data.remoteEtag,
        resolving: false,
        error: '',
      }
    } else if (data.direction === 'none') {
      ElMessage.success('数据库已是最新')
      await loadSyncStatus()
    } else if (data.direction === 'first_push') {
      // 修前这里调 doWebdavPush()，而那个函数的第一行是
      // `if (webdavBusy.value) return` —— 本函数 :154 已经把
      // webdavSyncing 置 true 了，webdavBusy 因此为真，
      // 于是 doWebdavPush / doWebdavPull **立即返回，什么都不做**。
      // 而首次配置（后端 sync/mod.rs 返回 direction:"first_push"，
      // "远程不存在，首次上传"）和本地没有 ETag 记录（"pull"）
      // 恰恰只能走这两条分支。用户点「检查同步」，按钮转一圈 HEAD 请求的
      // 时间然后停住：没有 toast、没有报错、没有上传也没有下载。
      // 再点还是这样，结论只能是"这功能是坏的"。
      // 现在把真正干活的抽成不带闩的 pushNow/pullNow，
      // 按钮上的 doWebdavPush/doWebdavPull 保留闩做并发保护。
      await pushNow()
    } else if (data.direction === 'pull') {
      await pullNow()
    } else {
      ElMessage.warning(data.message || '同步检查完成，但没有需要处理的改动')
      await loadSyncStatus()
    }
  } catch (error) {
    ElMessage.error(String(error))
    await loadSyncStatus()
  } finally {
    webdavSyncing.value = false
  }
}

// WebDAV 推送
async function doWebdavPush() {
  if (webdavBusy.value) return
  await pushNow()
}

/** 真正执行推送。不带 webdavBusy 闩：调用方可能已经持闩（见 checkWebdavSync）。 */
async function pushNow() {
  if (!settings.webdavUrl.trim()) {
    ElMessage.warning('请填写 WebDAV 地址')
    return
  }
  webdavSyncing.value = true
  try {
    const result = await casyContext.sync.push(
      settings.webdavUrl.trim(),
      settings.webdavUsername.trim(),
      settings.webdavPassword
    )
    if (result.ok && result.data?.success) {
      ElMessage.success(result.data.message || '推送成功')
      await loadSyncStatus()
    } else {
      // SyncResult 自带 success/message：HTTP 200 但后端判定失败时，
      // 只看 result.ok 会显示绿色的"推送成功"。
      ElMessage.error(result.data?.message || result.error || '推送失败')
      await loadSyncStatus()
    }
  } catch (error) {
    ElMessage.error(String(error))
    await loadSyncStatus()
  } finally {
    webdavSyncing.value = false
  }
}

// WebDAV 拉取
async function doWebdavPull() {
  if (webdavBusy.value) return
  await pullNow()
}

/** 真正执行拉取。不带 webdavBusy 闩，理由同 pushNow。 */
async function pullNow() {
  if (!settings.webdavUrl.trim()) {
    ElMessage.warning('请填写 WebDAV 地址')
    return
  }
  webdavSyncing.value = true
  try {
    const result = await casyContext.sync.pull(
      settings.webdavUrl.trim(),
      settings.webdavUsername.trim(),
      settings.webdavPassword
    )
    if (result.ok && result.data?.success) {
      // showClose 必须显式 false：Element Plus 的 alert 默认保留右上角 X
      // （messageBox.mjs 的 MESSAGE_BOX_DEFAULT_OPTS.alert 只关掉了
      // closeOnPressEscape / closeOnClickModal），点它以字符串 'close' reject。
      // 下面那个裸 catch 会把它原样喂给 ElMessage.error——
      // **一次成功的拉取之后，用户看到一条纯红 toast，内容是 "close"**。
      // 而且重启提示从没被确认过，应用继续跑在已经被替换掉的数据库文件上。
      await ElMessageBox.alert(
        '数据库已从云端拉取并覆盖本地。为确保数据一致性，应用即将重启（请手动重启）。',
        '拉取成功',
        { confirmButtonText: '我知道了', type: 'success', showClose: false, closeOnClickModal: false, closeOnPressEscape: false }
      )
      await loadSyncStatus()
    } else {
      ElMessage.error(result.data?.message || result.error || '拉取失败')
      await loadSyncStatus()
    }
  } catch (error) {
    // 用户关掉告知框不等于失败，不能再补一条红 toast
    if (!isUserDismissed(error)) ElMessage.error(String(error))
    await loadSyncStatus()
  } finally {
    webdavSyncing.value = false
  }
}

// 冲突解决：保留本地
async function resolveKeepLocal() {
  if (conflictState.value.resolving) return
  conflictState.value.resolving = true
  conflictState.value.error = ''
  try {
    const result = await casyContext.sync.resolveKeepLocal(
      settings.webdavUrl.trim(),
      settings.webdavUsername.trim(),
      settings.webdavPassword
    )
    if (result.ok && result.data?.success) {
      conflictState.value.show = false
      ElMessage.success(result.data.message || '已保留本地版本并上传')
      await loadSyncStatus()
    } else {
      // 失败不能关对话框：一关用户就丢了这个冲突的上下文，也不知道刚才
      // 点的那一下到底有没有生效，只会重复点。
      conflictState.value.error = result.data?.message || result.error || '操作失败'
      ElMessage.error(conflictState.value.error)
    }
  } catch (error) {
    conflictState.value.error = String(error)
    ElMessage.error(conflictState.value.error)
  } finally {
    conflictState.value.resolving = false
  }
}

// 冲突解决：保留远程
async function resolveKeepRemote() {
  if (conflictState.value.resolving) return
  conflictState.value.resolving = true
  conflictState.value.error = ''
  try {
    const result = await casyContext.sync.resolveKeepRemote(
      settings.webdavUrl.trim(),
      settings.webdavUsername.trim(),
      settings.webdavPassword
    )
    if (result.ok && result.data?.success) {
      conflictState.value.show = false
      // 同 doWebdavPull：X 会以 'close' reject，落到裸 catch 里就是一条红 toast。
      await ElMessageBox.alert(
        '已保留远程版本。为确保数据一致性，应用即将重启（请手动重启）。',
        '操作成功',
        { confirmButtonText: '我知道了', type: 'success', showClose: false, closeOnClickModal: false, closeOnPressEscape: false }
      )
      await loadSyncStatus()
    } else {
      conflictState.value.error = result.data?.message || result.error || '操作失败'
      ElMessage.error(conflictState.value.error)
    }
  } catch (error) {
    if (!isUserDismissed(error)) {
      conflictState.value.error = String(error)
      ElMessage.error(conflictState.value.error)
    }
  } finally {
    conflictState.value.resolving = false
  }
}

// 飞书拉取
async function doFeishuPull() {
  if (feishuBusy.value) return
  if (!feishuSyncInfo.value.appToken || !feishuSyncInfo.value.tableId) {
    ElMessage.warning('请先在设置中配置飞书表格')
    return
  }
  feishuPulling.value = true
  try {
    const result = await casyContext.sync.feishuPull(
      feishuSyncInfo.value.appToken,
      feishuSyncInfo.value.tableId
    )
    if (result.ok && result.data) showFeishuReport('拉取', result.data)
    else ElMessage.error(result.error || '拉取失败')
    await loadFeishuSyncInfo()
    await loadSyncStatus()
  } catch (error) {
    ElMessage.error(String(error))
  } finally {
    feishuPulling.value = false
  }
}

// 飞书推送
async function doFeishuPush() {
  if (feishuBusy.value) return
  if (!feishuSyncInfo.value.appToken || !feishuSyncInfo.value.tableId) {
    ElMessage.warning('请先在设置中配置飞书表格')
    return
  }
  feishuPushing.value = true
  try {
    const result = await casyContext.sync.feishuPush(
      feishuSyncInfo.value.appToken,
      feishuSyncInfo.value.tableId
    )
    if (result.ok && result.data) showFeishuReport('推送', result.data)
    else ElMessage.error(result.error || '推送失败')
    await loadFeishuSyncInfo()
    await loadSyncStatus()
  } catch (error) {
    ElMessage.error(String(error))
  } finally {
    feishuPushing.value = false
  }
}

/**
 * 飞书报告的呈现。口径抽到 modules/sync/feishuReport.ts，与设置页的
 * FeishuSettings 共用——修前那边是一份手抄的 `ElMessage.success('飞书数据拉取完成')`，
 * 把 report 整个丢掉，于是"50 条挂 40 条"也报绿色成功。
 *
 * report.errors 非空就是"部分成功"：后端在这种情况下**不会**刷新
 * last_pull_at/last_push_at，只报成功会让用户以为两边已经一致。
 */
function showFeishuReport(kind, report) {
  const view = describeFeishuReport(kind, report)
  feishuReportError.value = view.partial
  if (view.level === 'warning') ElMessage.warning(view.toast)
  else ElMessage.success(view.toast)
}

onMounted(() => {
  loadSyncStatus()
  loadFeishuSyncInfo()
})
</script>

<template>
  <div class="sync-status-view">
    <el-alert v-if="loadError" :title="loadError" type="error" :closable="false"><el-button text @click="loadSyncStatus">重试</el-button></el-alert>
    <el-row :gutter="16">
      <!-- WebDAV 同步 -->
      <!-- 修前只有 :span="12"。tauri.conf.json 的 minWidth 是 800，
           侧栏在 1100px 以下收成 68px，于是每张卡在最小窗宽下只剩约 280px 内宽
           （el-card 自带 20px 内边距）。Element Plus 的 .el-col-12 是
           flex:0 0 50%，不传 xs/sm 就没有响应式回退。
           .sync-actions 又是死 flex-row：三个按钮合计约 282px，
           而 .el-button 没有 white-space:nowrap，标签会从词中间折行
           （"🔄 检查同 / 步"）而不是裁切。 -->
      <el-col :xs="24" :sm="24" :md="12">
        <el-card>
          <template #header>
            <div class="card-header ui-row ui-row--between">
              <strong>☁️ WebDAV 同步</strong>
              <el-tag
                :type="syncStatus.webdav?.state === 'failed' ? 'danger' : syncStatus.webdav?.connected ? 'success' : 'info'"
                size="small"
              >
                {{ webdavStateText }}
              </el-tag>
            </div>
          </template>

          <!-- 失败原因必须显示：只把标签换成"最近检测失败"，用户不知道是密码错了还是地址 404 -->
          <el-alert
            v-if="syncStatus.webdav?.state === 'failed' && syncStatus.webdav?.error"
            :title="syncStatus.webdav.error"
            type="error"
            :closable="false"
            style="margin-bottom: 12px"
          />

          <el-form label-width="80px" size="default" :disabled="webdavBusy">
            <el-form-item label="地址">
              <el-input
                v-model="settings.webdavUrl"
                placeholder="https://dav.example.com/remote.php/dav/files/user/"
              />
            </el-form-item>
            <el-form-item label="用户名">
              <el-input v-model="settings.webdavUsername" placeholder="WebDAV 用户名" />
            </el-form-item>
            <el-form-item label="密码">
              <el-input
                v-model="settings.webdavPassword"
                type="password"
                show-password
                :placeholder="settings.webdavPassword_configured ? '已保存；留空则沿用' : 'WebDAV 密码'"
              />
            </el-form-item>
            <el-form-item>
              <el-button
                type="primary"
                :loading="webdavSaving"
                :disabled="webdavSyncing || webdavTesting"
                @click="saveWebdavConfig"
              >
                保存配置
              </el-button>
              <el-button
                :loading="webdavTesting"
                :disabled="webdavSyncing || webdavSaving"
                @click="testWebdav"
                :type="webdavTestResult ? (webdavTestOk ? 'success' : 'danger') : 'default'"
              >
                {{ webdavTestResult || '测试连接' }}
              </el-button>
            </el-form-item>
          </el-form>

          <div class="sync-actions">
            <el-button
              type="primary"
              :loading="webdavSyncing"
              @click="checkWebdavSync"
            >
              🔄 检查同步
            </el-button>
            <el-button
              type="success"
              :loading="webdavSyncing"
              @click="doWebdavPush"
            >
              ⬆️ 推送
            </el-button>
            <el-button
              type="warning"
              :loading="webdavSyncing"
              @click="doWebdavPull"
            >
              ⬇️ 拉取
            </el-button>
          </div>

          <el-descriptions :column="1" border size="small" style="margin-top: 12px">
            <el-descriptions-item v-if="syncStatus.webdav?.lastSync" label="上次同步">
              {{ syncStatus.webdav.lastSync }}
            </el-descriptions-item>
            <el-descriptions-item v-if="syncStatus.webdav?.lastCheckedAt" label="上次检测">
              {{ syncStatus.webdav.lastCheckedAt }}
            </el-descriptions-item>
            <el-descriptions-item v-if="!syncStatus.webdav?.lastSync && !syncStatus.webdav?.lastCheckedAt" label="状态">
              还没有同步记录
            </el-descriptions-item>
          </el-descriptions>
        </el-card>
      </el-col>

      <!-- 飞书同步 -->
      <el-col :xs="24" :sm="24" :md="12">
        <el-alert v-if="feishuInfoError" :title="`飞书同步信息读取失败：${feishuInfoError}`" type="error" :closable="false" style="margin-bottom: 12px"><el-button text @click="loadFeishuSyncInfo">重试</el-button></el-alert>
        <el-card>
          <template #header>
            <div class="card-header ui-row ui-row--between">
              <strong>🔄 飞书同步</strong>
              <el-tag
                :type="feishuSyncInfo.configured ? 'success' : 'info'"
                size="small"
              >
                {{ feishuSyncInfo.configured ? '已配置' : '未配置' }}
              </el-tag>
            </div>
          </template>

          <div class="sync-info">
            <el-descriptions :column="1" border size="small">
              <el-descriptions-item label="上次拉取">
                {{ feishuSyncInfo.lastPullAt || '无' }}
              </el-descriptions-item>
              <el-descriptions-item label="拉取记录数">
                {{ feishuSyncInfo.lastPullCount ?? '-' }}
              </el-descriptions-item>
              <el-descriptions-item label="上次推送">
                {{ feishuSyncInfo.lastPushAt || '无' }}
              </el-descriptions-item>
              <el-descriptions-item label="推送记录数">
                {{ feishuSyncInfo.lastPushCount ?? '-' }}
              </el-descriptions-item>
            </el-descriptions>
          </div>

          <!-- 部分失败要留在界面上：toast 会消失，而时间戳在有失败时并不刷新，
               用户需要能看到"到底哪几条没过过去"。 -->
          <el-alert
            v-if="feishuReportError"
            :title="feishuReportError"
            type="warning"
            :closable="false"
            style="margin-bottom: 12px"
          />

          <div class="sync-actions">
            <el-button
              type="primary"
              :loading="feishuPulling"
              :disabled="feishuBusy || !feishuSyncInfo.configured || !feishuSyncInfo.appToken || !feishuSyncInfo.tableId"
              @click="doFeishuPull"
            >
              ⬇️ 从飞书拉取
            </el-button>
            <el-button
              type="success"
              :loading="feishuPushing"
              :disabled="feishuBusy || !feishuSyncInfo.configured || !feishuSyncInfo.appToken || !feishuSyncInfo.tableId"
              @click="doFeishuPush"
            >
              ⬆️ 推送到飞书
            </el-button>
          </div>

          <el-alert
            v-if="!feishuSyncInfo.configured"
            title="请先在「设置」页面配置飞书凭证和表格信息"
            type="info"
            show-icon
            :closable="false"
            style="margin-top: 12px"
          />
        </el-card>
      </el-col>
    </el-row>

    <!-- 冲突解决器 -->
    <el-dialog
      v-model="conflictState.show"
      title="⚠️ 同步冲突"
      width="600px"
      :close-on-click-modal="false"
      :close-on-press-escape="false"
      :show-close="!conflictState.resolving"
    >
      <div class="conflict-resolver">
        <el-alert
          v-if="conflictState.error"
          :title="conflictState.error"
          type="error"
          :closable="false"
          style="margin-bottom: 12px"
        />

        <el-alert
          title="检测到数据库版本冲突"
          description="本地数据库和远程数据库的版本不一致，请选择要保留的版本。"
          type="warning"
          show-icon
          :closable="false"
        />

        <div class="conflict-compare">
          <el-row :gutter="20">
            <el-col :xs="24" :sm="24" :md="12">
              <el-card class="conflict-card local" shadow="hover">
                <template #header>
                  <div class="conflict-card-header ui-row ui-row--between">
                    <strong>💻 本地版本</strong>
                    <el-tag type="info" size="small">当前设备</el-tag>
                  </div>
                </template>
                <div class="conflict-detail">
                  <p><strong>ETag:</strong></p>
                  <code>{{ conflictState.localEtag || '未知' }}</code>
                  <p style="margin-top: 12px">保留此版本将上传本地数据库覆盖远程。</p>
                </div>
                <el-button
                  type="primary"
                  :loading="conflictState.resolving"
                  @click="resolveKeepLocal"
                  style="width: 100%; margin-top: 12px"
                >
                  保留本地版本
                </el-button>
              </el-card>
            </el-col>
            <el-col :xs="24" :sm="24" :md="12">
              <el-card class="conflict-card remote" shadow="hover">
                <template #header>
                  <div class="conflict-card-header ui-row ui-row--between">
                    <strong>☁️ 远程版本</strong>
                    <el-tag type="warning" size="small">WebDAV</el-tag>
                  </div>
                </template>
                <div class="conflict-detail">
                  <p><strong>ETag:</strong></p>
                  <code>{{ conflictState.remoteEtag || '未知' }}</code>
                  <p style="margin-top: 12px">保留此版本将下载远程数据库覆盖本地。</p>
                </div>
                <el-button
                  type="warning"
                  :loading="conflictState.resolving"
                  @click="resolveKeepRemote"
                  style="width: 100%; margin-top: 12px"
                >
                  保留远程版本
                </el-button>
              </el-card>
            </el-col>
          </el-row>
        </div>

        <el-alert
          title="注意"
          description="选择保留某个版本后，另一个版本的数据将被覆盖。请确保已备份重要数据。"
          type="info"
          show-icon
          :closable="false"
          style="margin-top: 16px"
        />
      </div>
    </el-dialog>

    <!-- 全局同步状态 -->
    <el-card style="margin-top: 16px">
      <template #header>
        <div class="card-header ui-row ui-row--between">
          <strong>📊 同步概览</strong>
          <el-button size="small" @click="loadSyncStatus" :loading="loading">刷新</el-button>
        </div>
      </template>

      <EmptyState
        v-if="!loading && !loadError && !syncStatus.webdav?.connected && !syncStatus.webdav?.configured && !feishuSyncInfo.configured"
        type="custom"
        hide-action
        title="尚未配置任何同步服务"
        description="填写左侧 WebDAV 连接信息并保存，或在「设置」中配置飞书表格。"
      />

      <p v-else-if="loading" class="sync-loading" role="status">正在读取同步状态…</p>

      <el-row :gutter="16" v-else-if="!loadError">
        <el-col :xs="24" :sm="24" :md="12">
          <el-statistic title="WebDAV 状态" :value="webdavStateText" />
        </el-col>
        <el-col :xs="24" :sm="24" :md="12">
          <el-statistic title="飞书状态" :value="feishuSyncInfo.configured ? '已配置' : '未配置'" />
        </el-col>
      </el-row>

      <p v-else class="sync-loading">同步状态读取失败，原因见页面顶部提示。</p>
    </el-card>
  </div>
</template>

<style scoped>
.sync-status-view {
  max-width: 1000px;
}

.sync-info {
  margin-bottom: 16px;
}

.sync-loading {
  color: var(--c-text-secondary);
  font-size: 13px;
  margin: 0;
  padding: 12px 0;
}

/* 修前没有 flex-wrap：三个按钮合计约 282px，而最小窗宽下这一行只有约 280px。
   .el-button 没有 white-space:nowrap，标签会从词中间折行成"🔄 检查同 / 步"。
   同级的 WebDAVSettings.vue 早就加了 wrap。 */
.sync-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  margin-top: 16px;
}

.conflict-resolver {
  padding: 8px 0;
}

.conflict-compare {
  margin-top: 16px;
}

.conflict-card {
  height: 100%;
}

.conflict-card.local {
  border-left: 4px solid var(--c-primary);
}

.conflict-card.remote {
  border-left: 4px solid var(--c-warning);
}

.conflict-detail {
  font-size: 14px;
  line-height: 1.6;
}

.conflict-detail code {
  background: var(--gray-50);
  padding: 4px 8px;
  border-radius: 4px;
  font-size: 12px;
  word-break: break-all;
}
</style>
