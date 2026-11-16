import { ElMessage, ElMessageBox } from 'element-plus'

/**
 * Element Plus 的确认框在用户点"取消"或关掉遮罩时，reject 的**是一个字符串**
 * `'cancel'` / `'close'`，而不是 Error。所以 `try { await confirm() } catch { return }`
 * 会把两件不同的事混成一码：
 *
 *   1. 用户主动放弃 —— 就该静默；
 *   2. 确认框根本没打开（组件树异常、ElMessageBox 未注入）—— 用户点了删除，
 *      什么都没发生，也没有任何提示。
 *
 * 这条判定在 src/ 下重复了十几处，收到这里一份，22 号模块再统一铺开。
 */
export function isUserDismissed(error: unknown): boolean {
  return error === 'cancel' || error === 'close'
}

export interface ConfirmActionOptions {
  type?: 'warning' | 'info' | 'error' | 'success'
  confirmButtonText?: string
  cancelButtonText?: string
  /** 破坏性操作用 `el-button--danger` / `el-button--warning` 把按钮染色 */
  confirmButtonClass?: string
  /** 确认框本身没打开时的提示文案 */
  failureHint?: string
}

/**
 * 打开确认框。返回 `true` 表示用户已确认。
 *
 * 打开失败时会自己给一句提示——调用方不需要再分神区分那两种情况。
 */
export async function confirmAction(
  message: string,
  title: string,
  options: ConfirmActionOptions = {},
): Promise<boolean> {
  try {
    await ElMessageBox.confirm(message, title, {
      type: options.type ?? 'warning',
      confirmButtonText: options.confirmButtonText,
      cancelButtonText: options.cancelButtonText,
      confirmButtonClass: options.confirmButtonClass,
    })
    return true
  } catch (error) {
    if (!isUserDismissed(error)) {
      ElMessage.error(options.failureHint ?? '操作确认未能打开，请重试')
    }
    return false
  }
}

export interface PromptActionOptions {
  inputValue?: string
  inputPlaceholder?: string
  /** 多行理由（拒绝建议、记录处理依据）用 textarea；默认单行 */
  inputType?: 'text' | 'textarea'
  inputPattern?: RegExp
  inputErrorMessage?: string
  inputValidator?: (value: string) => boolean | string
  confirmButtonText?: string
  cancelButtonText?: string
  /** 输入框本身没打开时的提示文案 */
  failureHint?: string
}

/**
 * 打开输入框。返回用户输入（已 trim）；用户取消或输入框没能打开时返回 `null`。
 *
 * 与 `confirmAction` 同一个理由：`ElMessageBox.prompt` 的取消也是 reject('cancel')，
 * 裸的 `try { await prompt() } catch { return }` 会把"用户放弃"和"框没打开"
 * 混成一码，后者让按钮看起来是死的。
 */
export async function promptAction(
  message: string,
  title: string,
  options: PromptActionOptions = {},
): Promise<string | null> {
  try {
    const result = await ElMessageBox.prompt(message, title, {
      inputValue: options.inputValue,
      inputPlaceholder: options.inputPlaceholder,
      inputType: options.inputType,
      inputPattern: options.inputPattern,
      inputErrorMessage: options.inputErrorMessage,
      inputValidator: options.inputValidator,
      confirmButtonText: options.confirmButtonText,
      cancelButtonText: options.cancelButtonText,
    })
    return String(result.value ?? '').trim()
  } catch (error) {
    if (!isUserDismissed(error)) {
      ElMessage.error(options.failureHint ?? '输入框未能打开，请重试')
    }
    return null
  }
}
