import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  base: "./",
  clearScreen: false,
  server: {
    port: 1421,
    strictPort: true,
    proxy: {
      "/__casy_dev_rpc": {
        target: "http://127.0.0.1:1422",
        changeOrigin: true,
        rewrite: (p) => p.replace(/^\/__casy_dev_rpc/, "/invoke"),
      },
      "/__casy_dev_asset": {
        target: "http://127.0.0.1:1422",
        changeOrigin: true,
        rewrite: (p) => p.replace(/^\/__casy_dev_asset/, "/asset"),
      },
    },
  },
});
