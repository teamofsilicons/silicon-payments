import { defineConfig } from "vite";

// The API only takes changes sent from its own address, so in development they are passed on as if they were.
const api = { target: "http://127.0.0.1:8860", headers: { origin: "http://localhost:8860" } };

// The docs pages are read from ../docs, the same files the CLI bundles.
export default defineConfig({
  server: { fs: { allow: [".."] }, proxy: { "/v1": api, "/auth": api } },
  build: { chunkSizeWarningLimit: 1500 },
});
