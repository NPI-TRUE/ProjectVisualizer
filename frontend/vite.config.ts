import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// In development run `pviz --no-open` (port 4747) and `npm run dev`:
// API and WebSocket calls are proxied to the Rust server.
export default defineConfig({
  plugins: [react()],
  server: {
    proxy: {
      "/api": { target: "http://127.0.0.1:4747", ws: true },
    },
  },
  build: {
    chunkSizeWarningLimit: 4000,
  },
});
