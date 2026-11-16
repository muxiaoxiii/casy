<script setup>
/**
 * 文档引擎状态（O1）
 *
 * DocumentEngineStatus 一直回传 9 个可用性字段，但此前只有 CaseFilesView 的
 * "引擎未就绪：{missing}" 用到其中两个——用户无法知道缺的是渲染器、坐标模型、
 * 韩文模型还是 layout 模型，也不知道该跑哪条命令补。这里集中展示 + 给下载指引。
 */
import { ref, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { tauriCallSafe } from '../../../core/tauriBridge'
import { Refresh, Warning, CircleCheck, QuestionFilled } from '../../../shared/icons'

const status = ref(null)
const loading = ref(false)
const error = ref('')
const copied = ref('')

// OCR provider 配置：内置引擎 / 兼容 API（endpoint + key + 协议族 + 超时）。
// 运行时模型未准备时切到 API 模式，识别功能不残缺。
const provider = ref('builtin')
const apiBaseUrl = ref('')
const apiProtocol = ref('mineru-compatible')
const apiTimeoutMs = ref('600000')
const apiKeyInput = ref('')
const apiKeyConfigured = ref(false)
/** 用户点了"撤销密钥"：本次保存把 ocr.api_key 置成 null（清空字符串表示保留） */
const revokeApiKey = ref(false)
const savingOcr = ref(false)
const testingOcr = ref(false)
const ocrTestResult = ref(null)
const apiWarningAcked = ref(false)

const CHECKS = [
  { key: 'rendererAvailable', label: '页面渲染器（pdftoppm）', hint: '扫描件/PDF 逐页渲染；macOS: brew install poppler，Windows 由 prepare-windows-renderer.ps1 提供' },
  { key: 'coordinateModelAvailable', label: '坐标模型（版面几何）', hint: '识别框与原件对齐；随 OCR 模型档位一起准备' },
  { key: 'koreanModelAvailable', label: '韩文识别模型', hint: '韩文候选识别；npm run prepare:ocr-models 后放入 models/korean-ppocrv5-mobile' },
  { key: 'layoutModelAvailable', label: '版面分析模型（PP-DocLayout）', hint: '表格/印章检测与阅读顺序；npm run prepare:ocr-models 后放入 models/layout' },
  { key: 'ovisModelAvailable', label: 'Ovis 视觉模型（可选）', hint: '复杂版面兜底；缺失时自动降级，不影响主流程' },
  { key: 'searchablePdfAvailable', label: '可搜索 PDF 生成', hint: 'OCR 后生成可搜索 PDF 与文字备份' },
]

const PROVIDER_LABELS = { builtin: '内置引擎（本地）', api: '兼容 API（远端）', myna: '兼容 API（远端）' }

async function load() {
  loading.value = true
  error.value = ''
  // 不要传 { silent: true }：tauriCallSafe 只收两个参数（rest 只解构第一个），
  // 第三个实参被静默丢弃——读代码的人会以为这里不会弹 toast。
  const result = await tauriCallSafe('get_document_engine_status', {})
  loading.value = false
  if (result.ok && result.data) status.value = result.data
  else { status.value = null; error.value = result.error || '引擎状态读取失败' }
}

function overall() {
  if (!status.value) return 'unknown'
  return status.value.available ? 'ready' : 'broken'
}

async function copyFixHint() {
  const text = [
    '# 一次性准备全部运行时模型（OCR 档位 + embedding + 字体）',
    'npm run runtime:prepare',
    '',
    '# 只补 OCR 模型（small 档默认）',
    'npm run prepare:ocr-models',
    '',
    '# 只补 embedding 模型',
    'npm run prepare:embed-models',
  ].join('\n')
  try {
    await navigator.clipboard.writeText(text)
    copied.value = true
    ElMessage.success('已复制准备命令')
    setTimeout(() => { copied.value = false }, 2000)
  } catch {
    ElMessage.warning('复制失败，请手动执行：npm run runtime:prepare')
  }
}

const ocrLoadError = ref('')

async function loadOcrSettings() {
  ocrLoadError.value = ''
  const result = await tauriCallSafe('get_settings', {})
  if (!result.ok || !result.data) {
    // 读失败不能让单选钮停在初始值 'builtin' 上：库里明明是 api 时，界面显示
    // "内置引擎"，用户点保存就把远端识别静默改回本地。宁可报错并禁止保存。
    ocrLoadError.value = result.error || 'OCR 设置读取失败'
    return
  }
  const settings = result.data
  provider.value = settings['ocr.provider'] || 'builtin'
  apiBaseUrl.value = settings['ocr.api_base_url'] || settings['ocr.myna_url'] || ''
  apiProtocol.value = settings['ocr.api_protocol'] || 'mineru-compatible'
  apiTimeoutMs.value = String(settings['ocr.api_timeout_ms'] || 600000)
  apiKeyConfigured.value = Boolean(settings['ocr.api_key_configured'])
}

async function saveOcrSettings() {
  if (ocrLoadError.value) {
    // 读失败后保存等于拿一份来路不明的表单覆盖真实配置
    ElMessage.error('设置尚未读取成功，不能保存')
    return false
  }
  savingOcr.value = true
  const payload = {
    'ocr.provider': provider.value,
    'ocr.api_base_url': apiBaseUrl.value.trim(),
    'ocr.api_protocol': apiProtocol.value,
    'ocr.api_timeout_ms': String(Number(apiTimeoutMs.value) || 600000),
  }
  // 密钥三态：不送这个键 = 保留；送 null = 清除；送字符串 = 替换。
  // （save_settings 里空字符串同样表示"保留"，所以撤销只能发 null。）
  if (apiKeyInput.value) payload['ocr.api_key'] = apiKeyInput.value
  else if (revokeApiKey.value) payload['ocr.api_key'] = null
  const result = await tauriCallSafe('save_settings', { settings: payload })
  savingOcr.value = false
  if (!result.ok) { ElMessage.error(result.error || '保存失败'); return false }
  ElMessage.success('OCR 设置已保存')
  apiKeyInput.value = ''
  revokeApiKey.value = false
  await Promise.all([loadOcrSettings(), load()])
  return true
}

async function onProviderChange(value) {
  if (value !== 'api' || apiWarningAcked.value) return
  // 首次切到 API 模式：法律文档将发送到第三方服务，显式告知后再放行
  try {
    await ElMessageBox.confirm(
      'API 模式会把案件文档发送到所配置的第三方 OCR 服务处理。本地优先产品默认使用内置引擎；请确认你信任该服务及其保密条款。',
      '切换到兼容 API 模式',
      { type: 'warning', confirmButtonText: '我已了解，继续', cancelButtonText: '取消' },
    )
    apiWarningAcked.value = true
  } catch {
    provider.value = 'builtin'
  }
}

async function testOcrConnection() {
  // test_ocr_api 不接收任何参数，读的是**已保存**的配置。原来"测试连接"按钮
  // 就摆在未保存的输入框旁边：改完 endpoint 直接点测试，测到的是旧地址，
  // 结果返回"连接成功"，用户据此判断新地址可用——完全指反。
  // 这里先落库再测，语义与按钮文案一致（与 AISettings 的"保存并测试"同构）。
  if (ocrLoadError.value) { ElMessage.error('设置尚未读取成功，不能测试'); return }
  if (provider.value === 'api' && !apiBaseUrl.value.trim()) {
    ocrTestResult.value = { ok: false, error: '请先填写 API 地址' }
    return
  }
  testingOcr.value = true
  ocrTestResult.value = null
  try {
    const saved = await saveOcrSettings()
    if (!saved) return
    const result = await tauriCallSafe('test_ocr_api', {})
    if (!result.ok) { ocrTestResult.value = { ok: false, error: result.error || '测试失败' }; return }
    ocrTestResult.value = result.data
  } finally {
    testingOcr.value = false
  }
}

onMounted(() => { void load(); void loadOcrSettings() })
</script>

<template>
  <section class="engine-settings ui-col">
    <header class="engine-head ui-row ui-row--between">
      <div>
        <h3>文档引擎</h3>
        <p class="engine-sub">OCR、版面分析与可搜索 PDF 的本地运行环境。模型文件按需准备，不随代码分发。</p>
      </div>
      <el-button :icon="Refresh" circle :loading="loading" title="重新探测" aria-label="重新探测" @click="load" />
    </header>

    <el-alert v-if="error" :title="error" type="error" :closable="false">
      <el-button text @click="load">重试</el-button>
    </el-alert>

    <template v-else-if="status">
      <div class="engine-overall" :class="overall()">
        <!-- 修前用 <component :is="'CircleCheck'">：靠 Element Plus 的全局图标注册
             按字符串解析。同一行的 Warning 却是从 shared/icons 显式引入的，
             两种写法混在一起；而且任何对 Element Plus 做部分 mock 的挂载
             （单测里很常见）都会让这个字符串解析不到，Vue 报一次 resolve 警告。 -->
        <el-icon :size="18"><Warning v-if="overall() === 'broken'" /><CircleCheck v-else-if="overall() === 'ready'" /><QuestionFilled v-else /></el-icon>
        <div>
          <strong>{{ overall() === 'ready' ? '引擎就绪' : '引擎未就绪' }}</strong>
          <span v-if="status.version"> · 版本 {{ status.version }}</span>
          <span v-if="status.executable" class="engine-path">{{ status.executable }}</span>
        </div>
      </div>

      <dl class="engine-facts">
        <div><dt>识别方式</dt><dd>{{ PROVIDER_LABELS[status.provider] || status.provider || '内置引擎' }}<span v-if="status.providerEndpoint" class="engine-endpoint">{{ status.providerEndpoint }}</span></dd></div>
      </dl>

      <ul class="engine-checks">
        <li v-for="check in CHECKS" :key="check.key" :class="{ ok: status[check.key], bad: !status[check.key] }">
          <span class="check-mark">{{ status[check.key] ? '✓' : '✕' }}</span>
          <span class="check-body">
            <strong>{{ check.label }}</strong>
            <small v-if="!status[check.key]">{{ check.hint }}</small>
          </span>
        </li>
      </ul>

      <div v-if="status.missing?.length" class="engine-missing">
        <p>缺失组件：{{ status.missing.join('、') }}</p>
        <el-button type="primary" size="small" @click="copyFixHint">{{ copied ? '已复制' : '复制准备命令' }}</el-button>
        <span class="engine-note">模型体积较大（OCR small 档约 30MB、embedding 约 135MB、layout 约 124MB），按需下载而非随安装包分发。</span>
      </div>
      <p v-else class="engine-all-good">全部组件就绪，无需额外准备。</p>
    </template>

    <p v-else-if="loading" class="engine-loading">正在探测本地引擎…</p>

    <!-- OCR provider 配置：始终可见——引擎不可用时更要能切到兼容 API -->
    <div class="engine-provider">
      <div class="provider-row">
        <span class="provider-label">识别方式</span>
        <el-radio-group v-model="provider" @change="onProviderChange">
          <el-radio value="builtin">内置引擎（本地）</el-radio>
          <el-radio value="api">兼容 API（远端）</el-radio>
        </el-radio-group>
      </div>
      <el-alert v-if="ocrLoadError" :title="ocrLoadError" type="error" :closable="false" show-icon>
        <el-button text type="primary" @click="loadOcrSettings">重新读取</el-button>
      </el-alert>

      <div v-if="provider === 'api'" class="provider-api">
        <el-form label-position="top" size="small" class="api-form">
          <el-form-item label="API 地址（endpoint）">
            <el-input v-model="apiBaseUrl" placeholder="https://your-ocr-service.example.com" />
          </el-form-item>
          <el-form-item label="协议族">
            <el-select v-model="apiProtocol" style="width: 100%">
              <el-option label="MinerU 兼容（Myna / MinerU 4.0 部署）" value="mineru-compatible" />
            </el-select>
          </el-form-item>
          <el-form-item label="API Key">
            <div class="secret-row">
              <el-input v-model="apiKeyInput" type="password" show-password autocomplete="new-password" :placeholder="apiKeyConfigured && !revokeApiKey ? '已保存；留空保留' : '未设置'" />
              <!-- 原来没有任何撤销入口：输入框留空表示"保留"，一旦存过 key 就再也清不掉，
                   只能改 provider 绕开，而钥匙串里的凭据一直有效。 -->
              <el-button v-if="apiKeyConfigured && !revokeApiKey" text type="danger" @click="revokeApiKey = true; apiKeyInput = ''">撤销密钥</el-button>
              <el-tag v-else-if="revokeApiKey" type="warning" size="small">保存后清除</el-tag>
            </div>
          </el-form-item>
          <el-form-item label="超时（毫秒）">
            <el-input v-model="apiTimeoutMs" placeholder="600000" />
          </el-form-item>
        </el-form>
        <p class="engine-note">API 模式把文档发送到第三方服务处理；密钥存入系统钥匙串、界面不回显。协议族后续将扩展（OpenAI 兼容视觉模型等）。</p>
      </div>

      <!-- 保存/测试必须留在 v-if 之外：原来整组按钮都挂在 provider==='api' 里，
           从 API 切回"内置引擎"时表单连按钮一起消失，只能改数据库才能切回来。 -->
      <div class="provider-actions">
        <el-button type="primary" size="small" :loading="savingOcr" :disabled="ocrLoadError" @click="saveOcrSettings">保存</el-button>
        <el-button size="small" :loading="testingOcr" :disabled="ocrLoadError" @click="testOcrConnection">保存并测试连接</el-button>
        <span v-if="ocrTestResult" class="test-result" :class="ocrTestResult.ok ? 'ok' : 'bad'">
          {{ ocrTestResult.ok ? (ocrTestResult.message || '连接成功') : (ocrTestResult.error || '连接失败') }}
        </span>
      </div>
      <p v-if="provider !== 'api'" class="engine-note">内置引擎在本地完成识别；运行时模型未准备时，可切换到兼容 API 模式，识别功能不残缺。</p>
    </div>
  </section>
</template>

<style scoped>
.engine-settings { gap: 16px; }
.engine-head h3 { margin: 0; font-size: 15px; }
.engine-sub { margin: 4px 0 0; font-size: 12px; color: var(--c-text-secondary); line-height: 1.6; }
.engine-overall { display: flex; align-items: center; gap: 10px; padding: 10px 12px; border-radius: 6px; font-size: 13px; }
.engine-overall.ready { background: var(--c-success-light); color: var(--c-success); }
.engine-overall.broken { background: var(--c-danger-light); color: var(--c-danger); }
.engine-overall.unknown { background: var(--c-bg-subtle); color: var(--c-text-secondary); }
.engine-path { display: block; font-size: 11px; color: var(--c-text-secondary); word-break: break-all; }
.engine-facts { margin: 0; }
.engine-facts dt { font-size: 12px; color: var(--c-text-secondary); }
.engine-facts dd { margin: 2px 0 0; font-size: 13px; }
.engine-endpoint { margin-left: 8px; font-size: 11px; color: var(--c-text-secondary); }
.engine-checks { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
.engine-checks li { display: flex; gap: 8px; padding: 8px 10px; border: 1px solid var(--c-border-light); border-radius: 6px; font-size: 13px; }
.engine-checks li.ok { color: var(--c-text-regular); }
.engine-checks li.bad { border-color: var(--c-warning); background: var(--c-warning-light); }
.check-mark { font-weight: 700; }
.engine-checks li.ok .check-mark { color: var(--c-success); }
.engine-checks li.bad .check-mark { color: var(--c-warning); }
.check-body { display: flex; flex-direction: column; gap: 2px; }
.check-body small { font-size: 11px; color: var(--c-text-secondary); line-height: 1.6; }
.engine-missing { display: flex; flex-direction: column; gap: 8px; align-items: flex-start; padding: 10px 12px; border-radius: 6px; background: var(--c-bg-subtle); font-size: 12px; }
.engine-missing p { margin: 0; color: var(--c-text-regular); }
.engine-note { color: var(--c-text-secondary); line-height: 1.6; }
.engine-all-good, .engine-loading { font-size: 12px; color: var(--c-text-secondary); }
.engine-provider { display: flex; flex-direction: column; gap: 10px; padding: 10px 12px; border: 1px solid var(--c-border-light); border-radius: 6px; }
.provider-row { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
.provider-label { font-size: 12px; color: var(--c-text-secondary); }
.provider-api { display: flex; flex-direction: column; gap: 4px; }
.api-form { max-width: 520px; }
.provider-actions { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.secret-row { display: flex; align-items: center; gap: 8px; width: 100%; }
.secret-row .el-input { flex: 1; }
.test-result { font-size: 12px; }
.test-result.ok { color: var(--c-success); }
.test-result.bad { color: var(--c-danger); }
</style>
