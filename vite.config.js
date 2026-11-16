import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { cpSync, mkdirSync } from 'node:fs'
import { fileURLToPath, URL } from 'node:url'

// https://vite.dev/config/
export default defineConfig({
  plugins: [vue(), {name:'offline-canvas-fonts',buildStart() { mkdirSync('public/excalidraw-assets',{recursive:true}); cpSync('node_modules/@excalidraw/excalidraw/dist/prod/fonts','public/excalidraw-assets/fonts',{recursive:true}) }}],
  define: {
    // Interpret locale messages as ASTs so packaged Tauri works with its strict CSP.
    __INTLIFY_JIT_COMPILATION__: true,
  },
  build: {
    // 交由 Rolldown 按动态 import 边界拆包。强制把 Element Plus 拆成多个共享块
    // 会破坏部分循环依赖，曾导致打包应用启动时 Qe 未定义、整个界面空白。
    chunkSizeWarningLimit: 900,
    // 多入口：`sticky.html` 是桌面便签小窗的独立根（V2 规格 §6.1）。
    // 它**不是**主入口的副本——便签窗复用 index.html 会把侧栏、tray 监听和
    // 全局 drop handler 再挂一遍，于是一次拖放往 Inbox 塞 N 条。
    // 两个入口共享同一份 node_modules 与 dist 根，所以 sticky.html 里写
    // 相对路径（/src/sticky-main.js）即可，不需要单独的 publicDir。
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL('./index.html', import.meta.url)),
        sticky: fileURLToPath(new URL('./sticky.html', import.meta.url)),
        pin: fileURLToPath(new URL('./pin.html', import.meta.url)),
        shelf: fileURLToPath(new URL('./shelf.html', import.meta.url)),
      },
    },
  },
  css: {
    devSourcemap: true, // 样式问题可定位到源码（自 rescue/978f3b2 吸收）
  },
  server: {
    port: 1420,
    strictPort: true,
    // Native builds and release evidence do not change browser modules.
    watch: { ignored: ['**/src-tauri/**', '**/outputs/**', '**/release/**'] },
  },
  resolve: {
    // Duplicate heavy editors/math deps split across lazy chunks.
    dedupe: ['@tiptap/core', '@tiptap/pm', 'prosemirror-model', 'prosemirror-state', 'prosemirror-transform', 'prosemirror-view', 'katex'],
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
  },
})
