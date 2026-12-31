import path from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import tailwindcss from "@tailwindcss/vite";
import solid from "@solidjs/vite-plugin";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function stripSameOriginHeader(proxyReq: { removeHeader(name: string): void }, req: { headers: { host?: string; origin?: string } }) {
  if (req.headers.host && req.headers.origin === `http://${req.headers.host}`) {
    proxyReq.removeHeader("origin");
  }
}

export default defineConfig({
  plugins: [tailwindcss(), solid()],
  resolve: {
    alias: {
      "~": path.resolve(__dirname, "./src"),
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    assetsInlineLimit: 0,
  },
  server: {
    host: "127.0.0.1",
    cors: false,
    proxy: {
      "/api": {
        target: "http://127.0.0.1:8742",
        changeOrigin: true,
        configure(proxy) {
          proxy.on("proxyReq", stripSameOriginHeader);
        },
      },
      "/art": {
        target: "http://127.0.0.1:8742",
        changeOrigin: true,
        configure(proxy) {
          proxy.on("proxyReq", stripSameOriginHeader);
        },
      },
    },
  },
});
