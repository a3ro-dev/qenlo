import { defineConfig } from "vite"
import vue from "@vitejs/plugin-vue"

// Relative base: the built page is served from a3ro-dev.github.io/qenlo/ next to
// docs/, assets/ and the legal pages, which the Pages workflow copies in.
export default defineConfig({
  base: "./",
  plugins: [vue()],
  build: { target: "es2022", assetsInlineLimit: 0 },
})
