import { onBeforeUnmount, onMounted } from 'vue'
import { onBeforeRouteLeave, useRouter } from 'vue-router'
import { ElMessageBox } from 'element-plus'

/**
 * 全局唯一一枚「有未保存的修改」对话框。
 *
 * 修前 `prompt` 是每个组件实例的局部变量。而设置页把 17 个分栏全部用
 * `visitedTabs + v-show` 留在树上（SettingsView.vue:199-229），其中 9 个
 * 各自注册了 useUnsavedForm/useFormBaseline，加上 SettingsView 自己那一枚——
 * 离开 /settings 时 vue-router 会**并行**跑完当前路由上所有 onBeforeRouteLeave。
 * 于是「主题改了没保存 + AI 配置改了没保存」一走，用户看到的是**两个叠在一起**
 * 的 ElMessageBox（都设了 closeOnClickModal: false）。
 *
 * 更难看的是交互：点最上面那个「放弃修改」，它的 guard 返回 true，
 * 底下那个还没应答，整个导航又被它按在 false 上——用户以为自己已经放弃了，
 * 其实一样都没丢，而眼前还留着一个模态框。
 *
 * 现在改为模块级共享：同一时刻只弹一枚，所有 guard 复用它的一次应答。
 * 每实例仍然各自记 `discardAfterNavigation`，所以确认放弃后该丢的照丢。
 */
let sharedPrompt: Promise<boolean> | null = null

/** Shared discard guard. It never saves credentials or starts integrations implicitly. */
export function useUnsavedForm(label: string, isDirty: () => boolean, isBusy: () => boolean = () => false, onDiscard?: () => void) {
  let disposed = false
  const router = useRouter()
  let discardAfterNavigation = false
  async function canLeave(discard = true) {
    if (isBusy()) return false
    if (!isDirty()) return true
    // 已经在问（另一次路由离开触发的）就复用那一枚，不叠加第二个模态框。
    // 各实例的 onDiscard 由自己的 afterEach 钩子负责，不会因为共用对话框而漏丢。
    if (!sharedPrompt) {
      sharedPrompt = ElMessageBox.confirm(`${label}有未保存的修改。离开后将丢弃这些内容。`, '保留修改？', {
        confirmButtonText: '放弃修改', cancelButtonText: '继续编辑', type: 'warning', closeOnClickModal: false,
      }).then(() => { if (disposed || isBusy()) return false; if (discard) onDiscard?.(); return true }, () => false)
        .finally(() => { sharedPrompt = null })
    }
    return sharedPrompt
  }
  const beforeUnload = (event: BeforeUnloadEvent) => {
    if (isDirty() || isBusy()) { event.preventDefault(); event.returnValue = '' }
  }
  onBeforeRouteLeave(async () => {
    const dirty = isDirty()
    const allowed = await canLeave(false)
    discardAfterNavigation = allowed && dirty
    return allowed
  })
  const stopNavigation = router.afterEach((_to, _from, failure) => {
    if (discardAfterNavigation && !failure) onDiscard?.()
    discardAfterNavigation = false
  })
  onMounted(() => window.addEventListener('beforeunload', beforeUnload))
  onBeforeUnmount(() => { disposed = true; stopNavigation(); window.removeEventListener('beforeunload', beforeUnload) })
  return { canLeave }
}
