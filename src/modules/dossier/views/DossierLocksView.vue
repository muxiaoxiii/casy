<!--
  M2.4 文件类型驱动的锁。

  设计依据：实施计划 §7 M2.4；外部参照 Perforce `+l` + typemap。

  这个界面要守住四件事：
  1. **绝不做无超时的锁**。TTL 有上下限，到期自动释放——持有人离职、宕机、
     断网之后，一把永久锁会挡住所有人，而没有任何机制能救（Perforce 的教训）。
  2. **锁策略按扩展名配置**。Word/PDF/扫描件默认独占（不可合并的二进制资产）；
     markdown/json/csv 默认不锁（可合并，加独占锁只是制造等待）。
  3. **全局可见：谁在改什么**。锁列表不是给持锁人看的，是给第二个人看的。
  4. **强制解锁有权限边界且留痕**。自己解自己的锁；解别人的锁要理由 +
     一条当事人不是持锁人的操作批次。孤儿锁可按持有者、按根批量解。
-->
<script setup>
import { ref, computed, onMounted } from 'vue'
import { casyContext } from '../../../core/plugin/context'
import { ElMessage } from 'element-plus'
import { promptAction } from '../../../shared/composables/useConfirmAction'

const dossier = casyContext.dossier

const dimensions = ref(null)
const fileId = ref('')
const holder = ref('')
const locks = ref([])
const policy = ref(null)
const status = ref(null)
const loading = ref(false)
/** 读取失败的原因。不静默：空列表看起来像"查过了，没有锁"。 */
const loadError = ref('')

const LOCK_KIND_LABELS = { exclusive: '独占', shared: '共享' }
const kindLabel = (value) => LOCK_KIND_LABELS[value] || value || '未登记'

const activeLocks = computed(() => locks.value.filter((lock) => !lock.releasedAt))

function reportError(res, fallback) {
  const message = (res && res.error) || fallback
  ElMessage.error(message)
  return message
}

async function load() {
  loading.value = true
  try {
    const list = await dossier.locks({ includeReleased: false, limit: 500 })
    if (!list.ok) {
      locks.value = []
      loadError.value = reportError(list, '读取锁列表失败')
      return
    }
    loadError.value = ''
    locks.value = list.data || []
  } finally {
    loading.value = false
  }
}

async function inspectPolicy() {
  if (!fileId.value.trim()) {
    ElMessage.warning('请输入文件实例 id')
    return
  }
  const [policyResult, statusResult] = await Promise.all([
    dossier.lockPolicy(fileId.value.trim()),
    dossier.lockStatus(fileId.value.trim()),
  ])
  if (!policyResult.ok) {
    // 修前这里直接 return，policy.value / status.value 仍是上一个 file id 的值。
    // 模板 :262 的 v-if="policy" 和 :279 的 v-if="status && status.locked"
    // 照原样渲染——用户在输入框里换了 id、点了「看锁状态」，
    // 屏幕上显示的却是**另一个文件**的扩展名、默认锁型和持锁人。
    // 而这个界面存在的唯一理由就是"全局可见：谁在改什么"：
    // 看到"现在没有锁"而去编辑一个其实被锁住的文件，
    // 正是这套机制要防的事故。
    policy.value = null
    status.value = null
    reportError(policyResult, '读取锁策略失败')
    return
  }
  policy.value = policyResult.data
  status.value = statusResult.ok ? statusResult.data : null
  if (status.value && status.value.locked) {
    // 这句话就是给第二个人的：谁持着、还有多久。
    ElMessage.warning(status.value.message)
  }
}

async function acquire() {
  if (!fileId.value.trim()) {
    ElMessage.warning('请输入文件实例 id')
    return
  }
  if (!holder.value.trim()) {
    ElMessage.warning('请先填持锁人——「谁在改什么」里的「谁」不能是空的')
    return
  }
  // 原来是 try { await prompt() } catch { return }：把"用户取消"和
  // "输入框根本没打开"混成一码，后者让取锁按钮看起来是死的。
  const ttlInput = await promptAction(
    '锁多少秒？30 秒到 24 小时。到期自动释放，不需要任何人记得去解。',
    '取锁',
    {
      inputPlaceholder: '例如 1800（30 分钟）',
      confirmButtonText: '取锁',
      cancelButtonText: '取消',
      failureHint: '取锁输入框未能打开，请重试',
    },
  )
  if (ttlInput === null) return
  const ttl = Number(ttlInput.trim())
  if (!Number.isFinite(ttl) || ttl <= 0) {
    ElMessage.warning('TTL 必须是正数（秒）')
    return
  }
  // dossier 在插件系统就绪前是 undefined（const dossier = casyContext.dossier
  // 存下的是 undefined，Proxy 对缺失服务不抛）。原来这里只判 !res.ok，
  // 一抛就连"取锁失败"都不说，按钮看着完全没反应。
  let res
  try {
    res = await dossier.acquireLock({
      fileId: fileId.value.trim(),
      holder: holder.value.trim(),
      ttlSeconds: ttl,
      lockKind: null,
      note: null,
    })
  } catch (e) {
    reportError({ error: e instanceof Error ? e.message : '' }, '取锁失败')
    return
  }
  if (!res.ok) {
    reportError(res, '取锁失败')
    return
  }
  ElMessage.success(`已取锁，${ttl} 秒后自动释放。`)
  await load()
  await inspectPolicy()
}

async function release(lock) {
  let res
  try {
    res = await dossier.releaseLock(lock.id, holder.value.trim() || lock.holder)
  } catch (e) {
    reportError({ error: e instanceof Error ? e.message : '' }, '释放失败')
    return
  }
  if (!res.ok) {
    reportError(res, '释放失败')
    return
  }
  ElMessage.success('已释放。')
  await load()
}

/**
 * 强制解锁。**权限边界**：理由必填，且必须关联一条当事人不是持锁人的操作批次。
 * 这里不替用户决定"我是管理员"——没有角色表，边界只能这么近似，界面上要说清。
 */
async function forceRelease(lock) {
  // 两段 prompt 原来各自 try/catch{ return }：输入框没能打开时强制解锁
  // 按钮看着完全没反应，而这个动作是要进审计的。
  const reason = await promptAction(
    `强制解开 ${lock.holder} 持的锁？必须写理由。`,
    '强制解锁',
    { inputPlaceholder: '例如：持有人已离职，设备交回', confirmButtonText: '下一步', cancelButtonText: '取消',
      failureHint: '理由输入框未能打开，请重试' },
  )
  if (reason === null) return
  const operationId = await promptAction(
    '关联哪一条操作批次？批次必须已计划好，且当事人不能是持锁人本人。',
    '操作批次',
    { inputPlaceholder: 'operation id', confirmButtonText: '解开', cancelButtonText: '取消',
      failureHint: '批次输入框未能打开，请重试' },
  )
  if (operationId === null) return
  const res = await dossier.forceReleaseLock(lock.id, holder.value.trim(), reason, operationId)
  if (!res.ok) {
    reportError(res, '强制解锁失败')
    return
  }
  ElMessage.success('已强制解开，审计里留了痕。')
  await load()
}

async function forceReleaseByHolder() {
  // 同上：两段 prompt 原来各自 try/catch{ return }
  const reason = await promptAction(
    '解开某个持有者的所有锁？用于"这个人离职了/休假了"。',
    '按持有者批量解锁',
    { inputPlaceholder: '例如：张三（已离职）', confirmButtonText: '下一步', cancelButtonText: '取消',
      failureHint: '理由输入框未能打开，请重试' },
  )
  if (reason === null) return
  const operationId = await promptAction('关联哪一条操作批次？', '操作批次', {
    inputPlaceholder: 'operation id',
    confirmButtonText: '解开',
    cancelButtonText: '取消',
    failureHint: '批次输入框未能打开，请重试',
  })
  if (operationId === null) return
  const res = await dossier.forceReleaseByHolder(holder.value.trim(), holder.value.trim(), reason, operationId)
  if (!res.ok) {
    reportError(res, '批量解锁失败')
    return
  }
  ElMessage.success(`解开了 ${res.data?.released ?? 0} 把锁。`)
  await load()
}

onMounted(async () => {
  const res = await dossier.retentionDimensions()
  dimensions.value = res.ok ? res.data : null
  await load()
})
</script>

<template>
  <div class="dossier-locks">
    <header class="dossier-header">
      <div>
        <h1>文件锁</h1>
        <p class="dossier-subtitle">
          <strong>绝不做无超时的锁</strong>：到期自动释放，不靠任何人记得去解。
          锁策略<strong>按扩展名</strong>配置——不可合并的二进制资产默认独占，
          可合并的结构化数据默认不锁。
        </p>
      </div>
      <el-button size="small" :loading="loading" @click="load">刷新</el-button>
    </header>

    <el-alert
      v-if="loadError"
      type="error"
      :closable="false"
      show-icon
      title="读取失败——下面的锁列表是空的，不是「查过了，没有锁」"
      class="dossier-alert"
    >
      {{ loadError }}
    </el-alert>

    <el-alert type="warning" :closable="false" show-icon title="为什么锁必须能过期" class="dossier-alert">
      持有人离职、宕机、断网之后，一把没有超时的锁会永久挡住所有人，而没有任何机制能救。
      TTL 上下限：{{ dimensions?.minTtlSeconds ?? 30 }} 秒到 {{ dimensions?.maxTtlSeconds ?? 86400 }} 秒，
      默认 {{ dimensions?.defaultTtlSeconds ?? 1800 }} 秒。
    </el-alert>

    <section class="dossier-panel">
      <h2>谁在改什么（{{ activeLocks.length }} 把生效中）</h2>
      <div class="dossier-spec-bar">
        <el-input v-model="holder" size="small" style="width: 160px" placeholder="持锁人（你）" />
        <el-button size="small" :disabled="!holder" @click="forceReleaseByHolder">
          按此人批量强制解锁
        </el-button>
      </div>
      <el-table :data="locks" size="small" max-height="360">
        <el-table-column label="文件" min-width="220" show-overflow-tooltip>
          <template #default="{ row }">
            <div>{{ row.fileName || row.fileId }}</div>
            <div class="dossier-dim dossier-mono">{{ row.relativePath || '' }}</div>
          </template>
        </el-table-column>
        <el-table-column label="持锁人" width="120">
          <template #default="{ row }">
            <strong>{{ row.holder }}</strong>
          </template>
        </el-table-column>
        <el-table-column label="类型" width="90">
          <template #default="{ row }">
            <el-tag size="small" :type="row.lockKind === 'shared' ? 'info' : 'warning'">
              {{ kindLabel(row.lockKind) }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column label="到期" width="180">
          <template #default="{ row }">{{ row.expiresAt || '未登记' }}</template>
        </el-table-column>
        <el-table-column label="状态" width="150">
          <template #default="{ row }">
            <el-tag v-if="!row.releasedAt" size="small" type="success">生效中</el-tag>
            <span v-else class="dossier-dim">
              已释放 {{ row.releasedAt }}
              <el-tag v-if="row.forcedBy" size="small" type="danger">强制</el-tag>
            </span>
          </template>
        </el-table-column>
        <el-table-column label="说明" min-width="160" show-overflow-tooltip>
          <template #default="{ row }">
            <div v-if="row.forcedReason" class="dossier-warn-text">{{ row.forcedReason }}</div>
            <div v-else-if="row.note">{{ row.note }}</div>
            <span v-else class="dossier-dim">—</span>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="220">
          <template #default="{ row }">
            <el-button v-if="!row.releasedAt" size="small" link @click="release(row)">释放</el-button>
            <el-button
              v-if="!row.releasedAt"
              size="small"
              link
              type="danger"
              @click="forceRelease(row)"
            >
              强制解锁
            </el-button>
            <span v-else class="dossier-dim">—</span>
          </template>
        </el-table-column>
        <template #empty>
          <span class="dossier-dim">现在没有任何生效中的锁。</span>
        </template>
      </el-table>
    </section>

    <section class="dossier-panel">
      <h2>单个文件</h2>
      <div class="dossier-spec-bar">
        <el-input
          v-model="fileId"
          size="small"
          style="width: 320px"
          placeholder="file id"
          @keyup.enter="inspectPolicy"
        />
        <el-button size="small" type="primary" :loading="loading" @click="inspectPolicy">看锁状态</el-button>
        <el-button size="small" :disabled="!fileId || !holder" @click="acquire">取锁</el-button>
      </div>

      <div v-if="policy" class="dossier-stats">
        <el-tag size="small" type="info">扩展名 {{ policy.extension || '无' }}</el-tag>
        <el-tag size="small" :type="policy.defaultKind ? 'warning' : 'success'">
          默认{{ policy.defaultKind ? kindLabel(policy.defaultKind) + '锁' : '不锁' }}
        </el-tag>
      </div>
      <p v-if="policy" class="dossier-hint">{{ policy.reason }}</p>

      <el-alert
        v-if="status && status.locked"
        type="warning"
        :closable="false"
        show-icon
        title="这个文件现在被锁着"
        class="dossier-alert"
      >
        {{ status.message }}
        <div class="dossier-hint">
          能等就等；等不了让管理员强制解锁——那需要理由和一条操作批次，而且会留痕。
        </div>
      </el-alert>
      <p v-else-if="status" class="dossier-hint">现在没有锁。结构化数据默认就不该有锁。</p>
    </section>

    <el-alert type="info" :closable="false" show-icon title="强制解锁的权限边界" class="dossier-alert">
      <ul class="dossier-rules">
        <li>理由必填，「无」「测试」这类占位文本不算。</li>
        <li>必须关联一条已计划的 <code>dossier_operations</code> 批次。</li>
        <li>批次的当事人不能是持锁人本人——否则授权这件事不成立。</li>
        <li>执行者不能是持锁人自己（那是普通释放的路）。</li>
      </ul>
      <p class="dossier-hint">
        这里没有角色表，所以"权限更高"是用"有一条当事人不同、已计划的批次"近似的。
        这是近似，不是等价——真正上线前应有 operator 表。
      </p>
    </el-alert>
  </div>
</template>

<style scoped>
.dossier-locks {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 12px;
  overflow: auto;
}

.dossier-header h1 {
  margin: 0 0 4px;
  font-size: 18px;
}

.dossier-dim {
  opacity: 0.65;
  font-size: 12px;
}

.dossier-warn-text {
  color: var(--el-color-warning);
  font-size: 12px;
}

.dossier-mono {
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
}

.dossier-alert {
  margin-bottom: 4px;
}

.dossier-rules {
  margin: 0;
  padding-left: 18px;
}

.dossier-panel h2 {
  margin: 0 0 8px;
  font-size: 15px;
}

.dossier-spec-bar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  margin-bottom: 8px;
}

.dossier-hint {
  display: block;
  margin: 4px 0 0;
  font-size: 12px;
  opacity: 0.75;
}

.dossier-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
</style>
