<script setup>
import { getCurrentWindow } from '@tauri-apps/api/window'
import { ref, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { confirmAction } from '../../../shared/composables/useConfirmAction'
import { open, save } from '@tauri-apps/plugin-dialog'
import { Download, Upload, Refresh } from '../../../shared/icons'
import { tauriCallSafe } from '../../../core/tauriBridge'
import { casyContext } from '../../../core/plugin/context'
import EmptyState from '../../../shared/components/EmptyState.vue'

const keychainBusy = ref(false)
async function backupKeyToKeychain() {
  keychainBusy.value = true
  try {
    const result = await tauriCallSafe('backup_database_key_to_keychain')
    if (!result.ok) { ElMessage.error(result.error || '钥匙串备份失败'); return }
    ElMessage.success('数据库密钥已备份到系统钥匙串，本地密钥保留')
  } finally { keychainBusy.value = false }
}

const backups = ref([])
const loadError = ref('')
const loading = ref(false)
const backingUp = ref(false)
const restoringId = ref(null)
// 逐份快照的校验结果：filename -> { ok, message }。
// 后端 list_backups 对每一行都回 verified:false / sha256:null（"按需轻量获取"），
// 这个"按需"以前前端没接——用户无法在恢复前确认某份快照还解不解得开。
const verifyingId = ref(null)
const verifyState = ref({})
const fullBusy = ref(false)
const password = ref('')
const confirmation = ref('')
const backupDialog = ref(false)
const backupMode = ref('export')
const backupPath = ref('')
// 完整备份/恢复失败的持久落点。修前只有一条 ElMessage.error，而
// abort_after_failed_self_check（portable_backup.rs）与 restore_backup 第 6 步
// （backup.rs）的错误是 250 字左右、带**三个绝对文件系统路径**的手动恢复指引：
// 恢复前的 casy.restore-previous、本次解包的 restore-XXXXXX、
// 恢复前的 pre-restore-<uuid>.casy。这三行字是本地路径的唯一出处。
// ElMessage 默认 3 秒自动消失、不可选中、不可复制——用户读完之前就没了。
const fullError = ref('')

async function chooseFull(mode) {
  try {
    const filters = [{ name: 'Casy 加密备份', extensions: ['casy'] }]
    // 默认名必须精确到分钟且用**本地**时间：write_archive 第一件事就是
    // "目标文件已存在，请选择新文件名"（导出永远不覆盖），而原来的
    // `toISOString().slice(0,10)` 既是 UTC 又是日粒度——UTC+8 用户在本地
    // 00:30 和 01:00 各导一次拿到同一个文件名，第二次必炸，
    // 而用户刚刚才在系统面板里确认过"替换"。
    const now = new Date()
    const pad = (n) => String(n).padStart(2, '0')
    const stamp = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}`
    const selected = mode === 'export'
      ? await save({ filters, defaultPath: `Casy-${stamp}.casy` })
      : await open({ filters, multiple: false, directory: false })
    if (typeof selected !== 'string') return
    backupMode.value = mode
    backupPath.value = selected
    password.value = ''
    confirmation.value = ''
    backupDialog.value = true
  } catch (error) { ElMessage.error(String(error)) }
}

async function submitFull() {
  // 导入态也要校验长度：Rust 侧 export/import 两条路都查 chars().count() < 10，
  // 而这里原来被 `backupMode === 'export' &&` 短路掉，导入时整行不执行。
  // 用 Array.from(...).length 而不是 .length：前者数字码点，与 Rust 的
  // chars().count() 和 WebDAVSettings 的写法一致（.length 数 UTF-16 单元，
  // 6 个 emoji 会算成 12，前端放行、后端打回，用户看不出原因）。
  const passwordLength = Array.from(password.value).length
  if (passwordLength < 10) {
    ElMessage.error('备份密码至少 10 个字符，两次输入必须一致；恢复时请输入原备份密码')
    return
  }
  if (backupMode.value === 'export' && password.value !== confirmation.value) {
    ElMessage.error('两次输入的密码不一致')
    return
  }
  if (fullBusy.value) return
  fullBusy.value = true
  fullError.value = ''
  try {
    const result = backupMode.value === 'export'
      ? await casyContext.backup.exportFull(backupPath.value, password.value)
      : await casyContext.backup.importFull(backupPath.value, password.value)
    if (!result.ok) {
      // 落成对话框里一条持久的 el-alert：可选中、可复制、不会自己消失。
      fullError.value = result.error || '操作失败'
      ElMessage.error('操作失败，请查看下方详情')
      forgetPassword()
      return
    }
    backupDialog.value = false
    forgetPassword()
    if (backupMode.value === 'import') {
      await ElMessageBox.alert('卷宗和数据库已恢复，界面将重新加载。外部服务的账号密钥需要在新机器上重新配置。', '恢复完成', { confirmButtonText: '重新加载', showClose: false })
      window.location.reload()
    } else ElMessage.success('完整加密备份已保存')
  } catch (error) {
    fullError.value = String(error) || '操作失败'
    ElMessage.error('操作失败，请查看下方详情')
  } finally { fullBusy.value = false }
}

/** 密码只在对话框打开期间驻留 ref：关闭（无论哪种方式）和失败都要清掉。 */
function forgetPassword() {
  password.value = ''
  confirmation.value = ''
}

function fmtSize(bytes) {
  if (bytes > 1024 * 1024) return (bytes / 1024 / 1024).toFixed(1) + ' MB'
  return Math.max(1, Math.round(bytes / 1024)) + ' KB'
}

async function load() {
  loading.value = true
  loadError.value = ''
  try {
    const result = await casyContext.backup.list()
    if (result.ok) backups.value = result.data || []
    else {
      // 失败时不能停在空列表上：#empty 插槽会渲染"还没有备份 / 点立即备份生成第一份"。
      // 库里明明有 20 份快照的用户会照这句话去做，把现有备份忘在一边。
      backups.value = []
      loadError.value = result.error || '备份列表读取失败'
    }
  } catch (error) {
    // catch 不能省：少了它，一次 reject 会让 loadError 保持 ''、backups 保持 []，
    // 于是上面注释里论证过"绝不允许"的那个错误态伪装成空态照样发生。
    backups.value = []
    loadError.value = String(error)
  } finally {
    loading.value = false
  }
}

async function createBackup() {
  if (backingUp.value || restoringId.value) return
  backingUp.value = true
  // try/finally：这两条路径上只要有一处抛错（IPC 之外的 load()、拼消息时的
  // TypeError），backingUp 就永远是 true，"立即备份"按钮转圈到下次刷新页面。
  try {
    const result = await casyContext.backup.create()
    if (!result.ok || !result.data) {
      ElMessage.error(result.error || '备份失败')
      return
    }
    ElMessage.success(`备份完成：${result.data.filename}（${fmtSize(result.data.sizeBytes)}）`)
    await load()
  } catch (error) {
    ElMessage.error(String(error))
  } finally {
    backingUp.value = false
  }
}

/** 单独校验一份快照：解密 + quick_check，只读，不动活动库。 */
async function verifyBackup(b) {
  if (verifyingId.value || restoringId.value) return
  verifyingId.value = b.filename
  try {
    const result = await casyContext.backup.verify(b.filename)
    verifyState.value = {
      ...verifyState.value,
      [b.filename]: result.ok
        ? { ok: true, message: '校验通过' }
        : { ok: false, message: result.error || '校验失败' },
    }
    if (!result.ok) ElMessage.error(`${b.filename} 校验失败：${result.error || '未知原因'}`)
  } catch (error) {
    verifyState.value = { ...verifyState.value, [b.filename]: { ok: false, message: String(error) } }
  } finally {
    verifyingId.value = null
  }
}

async function restoreBackup(b) {
  // 恢复期间整个库被维护锁占住，第二笔恢复/一次备份都只会拿到
  // "系统已处于维护模式中"这种和用户操作对不上号的后台术语。
  if (restoringId.value || backingUp.value) return
  // 恢复备份会覆盖整个库，确认框没能打开必须让用户知道，
  // 不能当成"用户取消"静默返回。
  if (!await confirmAction(
    `将用 ${b.modifiedAt} 的备份覆盖当前全部数据，并自动保存一份"恢复前快照"。覆盖后需要重启应用。确定继续？`,
    '恢复备份',
    { confirmButtonText: '恢复并关闭', cancelButtonText: '取消', type: 'warning',
      failureHint: '恢复确认未能打开，请重试' },
  )) return
  restoringId.value = b.filename
  try {
    const result = await casyContext.backup.restore(b.filename)
    if (result.ok) {
      try {
        await ElMessageBox.alert(
          '数据已恢复。点击确定关闭应用，重新打开即可使用恢复的数据。',
          '恢复完成',
          { confirmButtonText: '立即退出' },
        )
      } finally {
        // 用 try/finally 而不是 alert(...).finally(...)：后者在弹框被关掉时
        // 会留下一个未处理的 rejection，窗口却还是一样关掉。
        getCurrentWindow().close()
      }
    } else {
      ElMessage.error(result.error || '恢复失败')
    }
  } catch (error) {
    ElMessage.error(String(error))
  } finally {
    restoringId.value = null
  }
}

onMounted(() => {
  load()
})
</script>

<template>
  <div class="backup-settings">
    <section class="backup-intro">
      <h3>数据库密钥与系统钥匙串</h3>
      <p>新资料库默认使用本机密钥文件加密，不在首次打开时请求钥匙串。密钥文件与资料库一起由当前系统用户保管，请定期导出完整加密备份。</p>
      <p>你可以把 Casy 自己的数据库密钥备份到系统钥匙串。点击后系统可能要求授权；此操作保留本地密钥。已有资料库若仅在钥匙串保存密钥，打开时仍需授权。</p>
      <p>邮箱、日历等账号凭据在配置或使用对应功能时访问。</p>
      <el-button :loading="keychainBusy" @click="backupKeyToKeychain">将数据库密钥备份到钥匙串</el-button>
    </section>
    <div class="backup-intro">
      完整备份包含数据库、原始卷宗和本地文档产物，使用独立密码加密。请保管好密码，遗失后无法恢复。
    </div>

    <div class="backup-actions">
      <el-button type="primary" :icon="Download" :disabled="fullBusy" @click="chooseFull('export')">导出完整备份</el-button>
      <el-button :icon="Upload" :disabled="fullBusy" @click="chooseFull('import')">从完整备份恢复</el-button>
    </div>

    <el-dialog v-model="backupDialog" :title="backupMode === 'export' ? '导出完整备份' : '恢复完整备份'" width="480px" :close-on-click-modal="false" :close-on-press-escape="!fullBusy" :show-close="!fullBusy" :before-close="(done) => { if (!fullBusy) { forgetPassword(); done() } }">
      <div class="backup-path">{{ backupPath }}</div>
      <p v-if="backupMode === 'import'">将恢复案件及卷宗，并自动创建使用同一密码加密的恢复前备份。当前数据库将被替换，原始文件保留。</p>
      <el-form label-position="top" @submit.prevent="submitFull">
        <el-form-item label="备份密码"><el-input v-model="password" type="password" show-password :disabled="fullBusy" autocomplete="off" /></el-form-item>
        <el-form-item v-if="backupMode === 'export'" label="再次输入密码"><el-input v-model="confirmation" type="password" show-password :disabled="fullBusy" autocomplete="off" /></el-form-item>
      </el-form>
      <!-- 回滚保护失败时那三个绝对路径必须留在屏幕上：ElMessage 3 秒后
           自己消失且不可选中复制，而这是这些路径在界面上的唯一出处。 -->
      <el-alert v-if="fullError" :title="fullError" type="error" :closable="false" show-icon style="margin-top:12px" />
      <template #footer>
        <el-button :disabled="fullBusy" @click="forgetPassword(); backupDialog = false; fullError = ''">取消</el-button>
        <el-button type="primary" :loading="fullBusy" @click="submitFull">{{ backupMode === 'export' ? '加密并导出' : '恢复数据' }}</el-button>
      </template>
      <!-- 这段时间里整个应用的 DB 访问都是"维护模式，暂不可用"，
           没有说明的话用户看到的是一个静止页面加一个转圈按钮，
           分不清"正在干活"和"卡死了"。文案与 WebDAV 版保持同源。 -->
      <p v-if="fullBusy" class="tip" role="status">
        {{ backupMode === 'export' ? '正在收集卷宗与附件并加密' : '正在解密、校验并用本机密钥重新加密资料库' }}，耗时取决于资料大小，请保持应用开启。
      </p>
    </el-dialog>

    <h3 class="snapshot-title">本机数据库快照</h3>
    <p class="backup-note ui-text--caption">仅包含数据库，不包含卷宗原件，也不能代替完整备份。</p>

    <div class="backup-actions">
      <el-button type="primary" :loading="backingUp" :disabled="!!restoringId" @click="createBackup">立即备份</el-button>
      <el-button :icon="Refresh" :loading="loading" :disabled="!!restoringId" @click="load">刷新</el-button>
    </div>

    <el-alert v-if="loadError" :title="loadError" type="error" :closable="false" show-icon style="margin-bottom: 12px">
      <el-button size="small" text type="primary" @click="load">重试</el-button>
    </el-alert>

    <div v-loading="loading" class="backup-list">
      <div v-for="b in backups" :key="b.filename" class="backup-row">
        <span class="bf-name">{{ b.filename }}</span>
        <span class="bf-meta">
          {{ b.modifiedAt }} · {{ fmtSize(b.sizeBytes) }}
          <template v-if="verifyState[b.filename]">
            <span :class="verifyState[b.filename].ok ? 'bf-ok' : 'bf-bad'">{{ verifyState[b.filename].message }}</span>
          </template>
        </span>
        <el-button
          size="small"
          text
          :loading="verifyingId === b.filename"
          :disabled="!!restoringId || !!verifyingId"
          @click="verifyBackup(b)"
        >
          校验
        </el-button>
        <el-button
          size="small"
          type="warning"
          plain
          :loading="restoringId === b.filename"
          :disabled="!!restoringId || !!verifyingId"
          @click="restoreBackup(b)"
        >
          恢复此备份
        </el-button>
      </div>
      <div v-if="!loading && !loadError && backups.length === 0" class="backup-empty ui-text ui-text--secondary">
        <EmptyState type="custom" compact hide-action title="还没有备份" description="点击「立即备份」生成第一份加密快照。" />
      </div>
    </div>

    <div class="backup-note ui-text--caption">
      恢复操作会先自动保存当前数据的「恢复前快照」（pre-restore-*.db），误操作时可再回退。
    </div>
  </div>
</template>

<style scoped>
.backup-settings {
  max-width: 640px;
}
.backup-intro {
  font-size: 13px;
  color: var(--c-text-regular);
  line-height: 1.7;
  margin-bottom: 14px;
}
.backup-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  margin-bottom: 16px;
}
.backup-list {
  border: 1px solid var(--c-border);
  border-radius: 8px;
  min-height: 80px;
}
.backup-row {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 9px 14px;
  border-bottom: 1px solid var(--c-border-lighter);
}
.backup-row:last-child { border-bottom: none; }
.bf-name {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--c-text);
}
/* 修前没有 min-width:0 / overflow-wrap：这一格要渲染校验结果，
   而 rusqlite 的报错里带一串不带空格的绝对路径，会把整行顶宽。 */
.bf-meta { font-size: 12px; color: var(--c-text-secondary); min-width: 0; overflow-wrap: anywhere; }
.bf-ok { color: var(--el-color-success); margin-left: 6px; }
.bf-bad { color: var(--el-color-danger); margin-left: 6px; }
.backup-empty {
  padding: 24px;
  text-align: center;
}
.backup-note {
  margin-top: 12px;
}
.backup-path { overflow-wrap: anywhere; font-size: 12px; margin-bottom: 16px; }
.snapshot-title { font-size: 15px; margin: 28px 0 8px; }

</style>
