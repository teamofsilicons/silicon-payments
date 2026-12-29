import { defineConfig, type Connect, type Plugin } from "vite";
import { PAYMENTS_BACKEND_URL } from "./endpoints.js";

/** The server that pages call. It is written into the built site, so another one needs another build. */
function backend(fallback: string): string {
  const url = new URL(process.env.SILICON_PAYMENTS_BACKEND_URL?.trim() || fallback);
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if (url.protocol !== "https:" && !(url.protocol === "http:" && local)) throw new Error("SILICON_PAYMENTS_BACKEND_URL must be https.");
  return url.origin + url.pathname.replace(/\/+$/, "");
}

/** Sends a sign-in on to the server on this machine, as the redirects in vercel.json do on Vercel. */
const signIn = (to: string): Plugin => {
  const send: Connect.NextHandleFunction = (req, res, next) => {
    const asked = /^\/auth\/(start|callback)(\?.*)?$/.exec(req.url ?? "");
    if (!asked) return next();
    res.writeHead(307, { location: `${to}/v1/auth/${asked[1]}${asked[2] ?? ""}` }).end();
  };
  return { name: "payments-sign-in", configureServer: server => void server.middlewares.use(send), configurePreviewServer: server => void server.middlewares.use(send) };
};

export default defineConfig(({ command, isPreview }) => {
  // `pnpm dev` uses the local server (scripts/dev.py api), unless told otherwise.
  const to = backend(command === "serve" && !isPreview ? "http://localhost:8860" : PAYMENTS_BACKEND_URL);
  return {
    plugins: [signIn(to)],
    define: { "import.meta.env.SILICON_PAYMENTS_BACKEND_URL": JSON.stringify(to) },
    // The docs pages are read from ../docs, the same files the CLI bundles.
    server: { fs: { allow: [".."] } },
    build: { chunkSizeWarningLimit: 1500 },
  };
});
