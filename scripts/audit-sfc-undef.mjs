#!/usr/bin/env node
/**
 * SFC 未定义引用扫描器（audit-sfc-undef）
 *
 * 为什么存在这个脚本：
 *   `npx vue-tsc --noEmit` 对本仓库**不检查任何 `<script setup>` 的函数体**。
 *   根因：tsconfig 的 include 覆盖了 src 下全部 .vue 文件，而 src/env.d.ts 里的
 *   `declare module '*.vue'` 让 TS 把每个 .vue 都解析到那个 any 形状的全局声明上，
 *   vue-tsc 因此不再为 SFC 生成虚拟 TS 文件。实测：给文件加 lang="ts" 后
 *   TS2304 立刻出现，全项目打开则报 3629 个错（成本不可接受）。
 *
 *   后果是整整一类"必然运行时 ReferenceError"的缺陷在 CI 里完全隐形——
 *   例如 InboxView.vue 用了没 import 的 QuestionFilled（打开收件箱就白屏），
 *   IntakeProposalPanel.vue 用了图标库里根本不存在的 WarningFilled。
 *
 * 这个脚本做什么：
 *   用 @vue/compiler-sfc 拿 SFC 的真实绑定表（imports + 局部声明 + 宏产物），
 *   再用 @babel/parser 出 ESTree，最后用 @vue/compiler-core 的 walkIdentifiers
 *   找出「被引用但不在任何作用域里」的标识符。约等于给 SFC 补一个 no-undef。
 *
 * 用法：
 *   node scripts/audit-sfc-undef.mjs            # 全量扫描 src
 *   node scripts/audit-sfc-undef.mjs --paths a.vue,b.vue
 *   node scripts/audit-sfc-undef.mjs --json out.json
 *
 * 退出码：0 = 无未定义引用；1 = 有；2 = 自身用法/环境错误。
 */

import { readFileSync, writeFileSync, existsSync, readdirSync } from 'node:fs'
import path from 'node:path'
import { parse, compileScript } from '@vue/compiler-sfc'
import { parse as babelParse } from '@babel/parser'
import { walkIdentifiers } from '@vue/compiler-core'

/** 浏览器 / Node / TS 编译期全局：这些不 import 也合法。 */
const GLOBAL_IDS = new Set([
  // ECMAScript + DOM
  'console', 'window', 'document', 'navigator', 'location', 'history', 'localStorage',
  'sessionStorage', 'fetch', 'Request', 'Response', 'Headers', 'AbortController',
  'setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'requestAnimationFrame',
  'cancelAnimationFrame', 'queueMicrotask', 'structuredClone', 'atob', 'btoa',
  'Math', 'JSON', 'Date', 'Array', 'Object', 'String', 'Number', 'Boolean', 'RegExp',
  'Map', 'Set', 'WeakMap', 'WeakSet', 'Promise', 'Symbol', 'BigInt', 'Proxy', 'Reflect',
  'Error', 'TypeError', 'RangeError', 'SyntaxError', 'AggregateError',
  // TS 内置类型/工具类型（SFC 里 ref<Function>()、ref<Record<string, X>>() 很常见）
  'Function', 'Object', 'Array', 'String', 'Number', 'Boolean', 'Symbol',
  'parseInt', 'parseFloat', 'isNaN', 'isFinite', 'encodeURIComponent', 'decodeURIComponent',
  'encodeURI', 'decodeURI', 'Intl', 'Uint8Array', 'Uint8ClampedArray', 'Int8Array',
  'Uint16Array', 'Int16Array', 'Uint32Array', 'Int32Array', 'Float32Array', 'Float64Array',
  'BigInt64Array', 'BigUint64Array', 'ArrayBuffer', 'DataView', 'SharedArrayBuffer',
  'Blob', 'File', 'FileReader', 'FormData', 'URL', 'URLSearchParams', 'TextEncoder',
  'TextDecoder', 'Event', 'EventTarget', 'CustomEvent', 'MessageChannel', 'MessageEvent',
  'ResizeObserver', 'IntersectionObserver', 'MutationObserver', 'PerformanceObserver',
  'HTMLElement', 'HTMLInputElement', 'HTMLTextAreaElement', 'HTMLDivElement',
  'HTMLCanvasElement', 'HTMLImageElement', 'HTMLSelectElement', 'HTMLButtonElement',
  'HTMLAnchorElement', 'HTMLFormElement', 'SVGElement', 'Element', 'Node', 'NodeList',
  'DocumentFragment', 'ShadowRoot', 'CSSStyleDeclaration', 'getComputedStyle',
  'matchMedia', 'alert', 'confirm', 'prompt', 'open', 'close', 'focus', 'blur',
  'postMessage', 'addEventListener', 'removeEventListener', 'dispatchEvent',
  'requestIdleCallback', 'cancelIdleCallback', 'crypto', 'performance', 'screen',
  'Image', 'Audio', 'Option', 'Worker', 'WebSocket', 'XMLHttpRequest', 'DOMParser',
  'XMLSerializer', 'Notification', 'ClipboardItem', 'DragEvent', 'KeyboardEvent',
  'MouseEvent', 'PointerEvent', 'WheelEvent', 'FocusEvent', 'InputEvent', 'SubmitEvent',
  'IdleDeadline', 'ReportingObserver', 'VisualViewport', 'TrustedHTML', 'TrustedTypePolicy',
  // 截图标注（V2 §7）读原图字节后交给 createImageBitmap 解码：这是标准 DOM 全局，
  // 不是漏 import。之前这里没有它，标注覆盖层一落地就报了 2 条假未定义。
  'ImageBitmap', 'createImageBitmap',
  // Node（脚本自身运行环境，不会进 SFC，但兜底）
  'process', 'Buffer', 'global', 'globalThis', 'require', 'module', 'exports', '__dirname',
  // TS 编译期（SFC 里可能出现 type 引用）
  'Record', 'Partial', 'Required', 'Readonly', 'Pick', 'Omit', 'Exclude', 'Extract',
  'NonNullable', 'ReturnType', 'Parameters', 'InstanceType', 'Awaited', 'Iterable',
  'Iterator', 'IterableIterator', 'AsyncIterable', 'AsyncIterator', 'unknown', 'never',
  'any', 'void', 'undefined', 'null', 'true', 'false', 'this', 'super', 'arguments',
])

/** vue / element-plus 的编译器宏，以及本项目统一放行的显式全局。 */
const MACRO_IDS = new Set([
  'defineProps', 'defineEmits', 'defineExpose', 'defineOptions', 'defineSlots',
  'defineModel', 'withDefaults', 'defineAsyncComponent', 'defineComponent',
])

/** 递归收集 roots 下的 .vue 文件（跳过 node_modules / dist）。 */
function listVueFiles(roots) {
  const out = []
  for (const root of roots) {
    if (!existsSync(root)) continue
    if (root.endsWith('.vue')) {
      out.push(root)
      continue
    }
    const stack = [root]
    while (stack.length) {
      const dir = stack.pop()
      let entries
      try {
        entries = readdirSync(dir, { withFileTypes: true })
      } catch {
        continue
      }
      for (const entry of entries) {
        const full = path.join(dir, entry.name)
        if (entry.isDirectory()) {
          if (entry.name === 'node_modules' || entry.name === 'dist' || entry.name === '.git') continue
          stack.push(full)
        } else if (entry.name.endsWith('.vue')) {
          out.push(full)
        }
      }
    }
  }
  return [...new Set(out)].sort()
}

/** 解析一段源码为 ESTree（供 <script setup> 原文与编译产物两处复用）。 */
function toAst(code) {
  return babelParse(code, {
    sourceType: 'module',
    plugins: [
      'typescript',
      ['decorators', { decoratorsBeforeExport: true }],
      'classProperties',
      'classPrivateProperties',
      'classStaticBlock',
      'importAttributes',
      'explicitResourceManagement',
    ],
  })
}

/**
 * 收集合法绑定：imports、局部声明、宏产物。
 *
 * compileScript 的 bindings 只覆盖 `<script setup>` 作用域；对 Options API
 * （`<script>export default X</script>`）文件，import 进来的名字不在其中，
 * 所以额外扫一遍 AST 顶层的 import 与声明，避免把合法 import 误报成未定义。
 */
function resolveBindings(descriptor, filename) {
  const names = new Set()
  let opaqueProps = false
  try {
    const compiled = compileScript(descriptor, { id: filename, genDefaultAs: '__sfc__' })
    for (const name of Object.keys(compiled.bindings || {})) names.add(name)
  } catch {
    /* 宏用法特殊导致编译失败：靠下面的 AST 扫描兜底 */
  }

  const block = descriptor.scriptSetup || descriptor.script
  if (block) {
    try {
      const ast = toAst(block.content)
      for (const stmt of ast.program.body) {
        if (stmt.type === 'ImportDeclaration') {
          for (const spec of stmt.specifiers || []) names.add(spec.local.name)
        } else if (stmt.type === 'VariableDeclaration') {
          for (const decl of stmt.declarations || []) {
            // ObjectPattern 不能跳过：`const { t, locale } = useI18n()` 是 Vue SFC 里
            // 最常见的解构声明，漏掉它就会把 t/locale 报成未定义——那种误报会让
            // 整个闸门失去可信度，真正的 bug 也会被一起忽略。
            if (decl.id.type === 'Identifier') names.add(decl.id.name)
            else if (decl.id.type === 'ObjectPattern') addPatternNames(decl.id, names)
            else if (decl.id.type === 'ArrayPattern') addPatternNames(decl.id, names)
          }
        } else if (stmt.type === 'FunctionDeclaration' || stmt.type === 'ClassDeclaration') {
          if (stmt.id?.name) names.add(stmt.id.name)
        } else if (stmt.type === 'ExportNamedDeclaration' && stmt.declaration) {
          const d = stmt.declaration
          if (d.type === 'VariableDeclaration') {
            for (const decl of d.declarations || []) {
              if (decl.id.type === 'Identifier') names.add(decl.id.name)
            }
          } else if (d.id?.name) names.add(d.id.name)
        }
      }
      // `defineProps(nodeViewProps)` 这类把 props 定义整体外包给一个导入标识符的
      // 写法，props 名字在别的文件里，本文件 AST 看不到。此时模板里的 `_ctx.<name>`
      // 无法判断是不是 props，一律不再报（宁可放过，不可误报成 P0）。
      if (usesOpaqueProps(block.content)) opaqueProps = true
    } catch {
      /* 解析不了就只用 compileScript 的结果 */
    }
  }
  return { names, opaqueProps }
}

/** 解构声明（const { a, b: c } = … / const [x, ...ys] = …）里引入的每个绑定名。 */
function addPatternNames(pattern, names) {
  for (const prop of pattern.properties || []) {
    if (prop.type === 'RestElement') addPatternNames(prop.argument, names)
    else if (prop.value?.type === 'Identifier') names.add(prop.value.name)
    else if (prop.value) addPatternNames(prop.value, names)
  }
  for (const element of pattern.elements || []) {
    if (!element) continue
    if (element.type === 'Identifier') names.add(element.name)
    else if (element.type === 'RestElement') addPatternNames(element.argument, names)
    else addPatternNames(element, names)
  }
}

/** props 定义来自外部标识符（Tiptap 的 nodeViewProps 等），本文件无法枚举其名字。 */
function usesOpaqueProps(content) {
  const stripped = content.replace(/\/\/.*$/gm, '').replace(/\/\*[\s\S]*?\*\//g, '')
  return /defineProps\s*\(\s*[A-Za-z_$][\w$]*\s*[,)]/.test(stripped)
}

/**
 * Vue 代码生成期的运行时助手前缀约定：_resolveComponent / _createElementBlock /
 * _hoisted_1 / _withCtx … 这些由 compileScript 的产物引用，但声明在它不会生成的
 * 前导段里。按约定过滤，避免整片误报。
 */
const CODEGEN_HELPER = /^(_[a-z]|_hoisted_\d+|_Fragment$|_Teleport$|_Suspense$|_KeepAlive$|_BaseTransition|_TransitionGroup?$|_Transition$)/

/** Vue 内置组件、Element Plus 与 vue-router 的全局组件：模板里不需要 import 就能用。 */
const BUILTIN_COMPONENTS = new Set([
  'Transition', 'BaseTransition', 'TransitionGroup', 'KeepAlive', 'Teleport', 'Suspense',
  'transition', 'keep-alive', 'teleport', 'suspense', 'component', 'slot',
  'RouterLink', 'RouterView', 'router-link', 'router-view',
])

const isGlobalComponent = (name) =>
  BUILTIN_COMPONENTS.has(name) || /^el-/i.test(name) || /^[Ee]l[A-Z]/.test(name)

/** PascalCase <-> kebab-case，用于把模板写法对回报表里的 import 名。 */
function componentAliases(name) {
  const set = new Set([name])
  const kebab = name.replace(/([a-z0-9])([A-Z])/g, '$1-$2').replace(/([A-Z])([A-Z][a-z])/g, '$1-$2').toLowerCase()
  const pascal = name.replace(/-([a-z0-9])/g, (_, c) => c.toUpperCase())
  set.add(kebab)
  set.add(pascal)
  set.add(pascal.charAt(0).toUpperCase() + pascal.slice(1))
  return set
}

/**
 * 在一棵 ESTree 上找出「被引用但不在 knownIds 里」的标识符。
 * templateAsts 为真时额外检查 _resolveComponent("X") 里的字符串参数——
 * 那是模板里写了、script 却没 import 的组件（编译器对未知组件的标准产物）。
 */
function findUndefined(ast, knownIds, onFound, checkComponents = false, opaqueProps = false) {
  walkIdentifiers(
    ast,
    (node, _parent, _stack, isReference, isLocal) => {
      if (!isReference || isLocal) return
      const name = node.name
      if (!name || knownIds.has(name) || name.startsWith('__VLS')) return
      if (CODEGEN_HELPER.test(name)) return
      onFound(name, node.loc?.start?.line ?? 0, node.loc?.start?.column ?? 0, 'ref')
    },
    true,
    [],
    Object.fromEntries([...knownIds].map((k) => [k, true])),
  )

  if (!checkComponents) return
  const seen = new Set()
  const walk = (n) => {
    if (!n || typeof n !== 'object') return
    if (Array.isArray(n)) {
      n.forEach(walk)
      return
    }
    if (
      n.type === 'CallExpression' &&
      n.callee?.type === 'Identifier' &&
      n.callee.name === '_resolveComponent' &&
      n.arguments?.[0]?.type === 'StringLiteral'
    ) {
      const raw = n.arguments[0].value
      const name = String(raw)
      if (!seen.has(name)) {
        seen.add(name)
        if (isGlobalComponent(name)) {
          /* 全局可用 */
        } else if (![...componentAliases(name)].some((a) => knownIds.has(a))) {
          onFound(name, null, null, 'component')
        }
      }
    }
    // 模板里的裸函数/变量引用会被编译成 `_ctx.<name>`（例如 {{ getCaseName(t) }}
    // → `_toDisplayString(_ctx.getCaseName(_ctx.task))`）。这些名字不在 setup
    // 作用域里就是必然的运行时 TypeError——比组件缺失更隐蔽，因为标识符本身合法、
    // 也不在 script 里出现，纯 AST 扫描完全看不到。
    if (
      n.type === 'MemberExpression' &&
      !n.computed &&
      n.object?.type === 'Identifier' &&
      n.object.name === '_ctx' &&
      n.property?.type === 'Identifier'
    ) {
      const name = n.property.name
      // `$slots`/`$emit`/`$t`/`$router`… 是 Vue 实例属性，模板里合法
      if (name.startsWith('$')) {
        /* 实例属性 */
      } else if (!seen.has(`ctx:${name}`) && !knownIds.has(name) && !opaqueProps) {
        seen.add(`ctx:${name}`)
        onFound(name, null, null, 'template-ref')
      }
    }
    for (const key of Object.keys(n)) {
      if (key === 'loc' || key === 'start' || key === 'end' || key === 'range') continue
      walk(n[key])
    }
  }
  walk(ast)
}

function scanFile(file) {
  const content = readFileSync(file, 'utf8')
  const descriptor = parse(content, { filename: file }).descriptor
  if (!descriptor.script && !descriptor.scriptSetup) {
    return { file, skipped: 'no <script>', issues: [] }
  }

  const { names: bindings, opaqueProps } = resolveBindings(descriptor, file)
  const knownIds = new Set([...GLOBAL_IDS, ...MACRO_IDS, ...bindings])
  const issues = []
  const seen = new Set()

  const push = (name, line, col, kind) => {
    const key = `${kind}:${name}`
    if (seen.has(key)) return
    seen.add(key)
    issues.push({ name, line, col, kind })
  }

  // Pass A：原始 <script setup> 源码，行号/列号直接对应 .vue 文件，可点。
  const scriptBlock = descriptor.scriptSetup || descriptor.script
  const lineOffset = (scriptBlock.loc?.start?.line ?? 1) - 1
  try {
    const scriptAst = toAst(scriptBlock.content)
    findUndefined(scriptAst, knownIds, (name, line, col, kind) =>
      push(name, line + lineOffset, col, kind),
    )
  } catch (err) {
    return { file, skipped: `script parse error: ${err.message}`, issues: [] }
  }

  // Pass A2：TS 泛型标注写在了没有 lang="ts" 的 SFC 里。
  // 这类文件 @vue/compiler-sfc 不开 TypeScript 解析器，标注会被当普通 JS 求值：
  // `ref<HTMLElement | null>(null)` → `(ref < HTMLElement) | (null > null)` === 0，
  // 于是拿到的是数字 0 而不是 ref，Vue 每次挂载都警告
  // "Template ref used on a non-ref value"。
  // typecheck 发现不了（它根本不看这些文件），未定义引用扫描也发现不了（标识符都合法）。
  if (!descriptor.scriptSetup?.lang || !/tsx?$/i.test(descriptor.scriptSetup.lang)) {
    // 逐行剥注释再匹配：解释这个坑的注释里本身就会写出 `ref<HTMLElement|null>(null)`，
    // 不剥会自己报自己；逐行处理则行号天然准确。
    const genericRe = /\b(ref|reactive|computed|shallowRef|shallowReactive|customRef)\s*<[^(\n]*>\s*\(/
    scriptBlock.content.split('\n').forEach((rawLine, idx) => {
      const line = rawLine.replace(/\/\/.*$/, '').replace(/\/\*.*?\*\//g, '')
      const hit = genericRe.exec(line)
      if (hit) push(hit[1], idx + (scriptBlock.loc?.start?.line ?? 1), null, 'ts-generic-in-js-sfc')
    })
  }

  // Pass B：编译出的内联 render 函数，用来抓模板里引用的未定义组件/变量
  // （例如 <WarningFilled />——script 里没有它，只有模板有）。
  // 生成代码的行号不对应源文件，所以这里一律只报名字，不带行号。
  try {
    const inlined = compileScript(descriptor, {
      id: file,
      inlineTemplate: true,
      genDefaultAs: '__sfc__',
    })
    const renderAst = toAst(inlined.content)
    findUndefined(renderAst, knownIds, (name) => push(name, null, null, 'template'), true, opaqueProps)
  } catch {
    /* 模板编译失败：Pass A 的结果仍然有效 */
  }

  return { file, issues }
}

function main() {
  const args = process.argv.slice(2)
  const jsonIdx = args.indexOf('--json')
  const jsonPath = jsonIdx >= 0 ? args[jsonIdx + 1] : null
  let roots = args
    .filter((a, i) => !a.startsWith('--') && args[i - 1] !== '--json')
    .flatMap((a) => a.split(','))
    .map((s) => s.trim())
    .filter(Boolean)

  if (!roots.length) roots = ['src']

  const files = []
  for (const root of roots) {
    if (root.endsWith('.vue')) {
      if (existsSync(root)) files.push(root)
    } else {
      files.push(...listVueFiles([root]))
    }
  }

  if (!files.length) {
    console.error('未找到任何 .vue 文件')
    process.exit(2)
  }

  const results = files.map(scanFile)
  const bad = results.filter((r) => r.issues.length)
  const skipped = results.filter((r) => r.skipped)

  for (const r of bad) {
    console.log(`\n${r.file}`)
    for (const i of r.issues) {
      if (i.kind === 'ts-generic-in-js-sfc') {
        console.log(`  ${i.line}  '${i.name}<...>()' TS 泛型标注写在了没有 lang="ts" 的 SFC 里，会被当 JS 求值`)
        continue
      }
      if (i.kind === 'template-ref') {
        console.log(`  模板  '${i.name}' 模板里引用了但 script 里没有这个名字（缺 import / 缺声明 / 拼写错误）`)
        continue
      }
      const at = i.line == null ? '模板' : `${i.line}:${i.col}`
      const hint = i.line == null ? '模板里用了但 script 未 import 的组件' : '未定义（缺 import 或拼写错误）'
      console.log(`  ${at}  '${i.name}' ${hint}`)
    }
  }

  console.log(`\n扫描 ${results.length} 个 .vue 文件：`)
  console.log(`  · 有未定义引用：${bad.length} 个文件 / ${bad.reduce((n, r) => n + r.issues.length, 0)} 处`)
  console.log(`  · 跳过（无 script 或解析失败）：${skipped.length} 个`)
  if (skipped.length) {
    for (const s of skipped) console.log(`      - ${s.file} (${s.skipped})`)
  }

  if (jsonPath) {
    writeFileSync(
      jsonPath,
      JSON.stringify(
        {
          scanned: results.length,
          filesWithIssues: bad.length,
          totalIssues: bad.reduce((n, r) => n + r.issues.length, 0),
          issues: bad,
          skipped,
        },
        null,
        2,
      ),
    )
    console.log(`  · JSON 报告：${jsonPath}`)
  }

  process.exit(bad.length ? 1 : 0)
}

export { listVueFiles, scanFile }

// 只有直接 `node scripts/audit-sfc-undef.mjs` 时才跑 CLI；
// 被 tests/ 里的 Vitest import 时只导出函数，避免 process.exit 杀掉测试进程。
if (process.argv[1] && import.meta.url.endsWith(path.basename(process.argv[1]))) {
  main().catch((err) => {
    console.error('扫描器自身失败：', err)
    process.exit(2)
  })
}
