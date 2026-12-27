import { Readable } from "node:stream";
import { defineConfig, type Connect, type Plugin } from "vite";
import { site } from "./server/site.js";

/** Runs the site's own server code (server/site.ts) here, for the addresses vercel.json gives it on Vercel. */
const serve: Connect.NextHandleFunction = async (req, res, next) => {
  if (!/^\/(api|auth|health|healthz|readyz)(\/|\?|$)/.test(req.url ?? "")) return next();
  const body = req.method === "GET" || req.method === "HEAD" ? {} : { body: Readable.toWeb(req) as BodyInit, duplex: "half" };
  try {
    const answer = await site(new Request(`http://${req.headers.host}${req.url}`, { method: req.method, headers: req.headers as Record<string, string>, ...body }));
    res.statusCode = answer.status;
    answer.headers.forEach((value, name) => name !== "set-cookie" && res.setHeader(name, value));
    res.setHeader("set-cookie", answer.headers.getSetCookie());
    res.end(Buffer.from(await answer.arrayBuffer()));
  } catch (error) {
    next(error);
  }
};
const ownServer: Plugin = {
  name: "payments-site",
  configureServer: server => void server.middlewares.use(serve),
  configurePreviewServer: server => void server.middlewares.use(serve),
};

export default defineConfig(({ command, isPreview }) => {
  // On this machine the site asks the local server (scripts/dev.py api), unless told otherwise.
  if (command === "serve" || isPreview) process.env.SILICON_PAYMENTS_BACKEND_URL ||= "http://localhost:8860";
  return {
    plugins: [ownServer],
    // The docs pages are read from ../docs, the same files the CLI bundles.
    server: { fs: { allow: [".."] } },
    build: { chunkSizeWarningLimit: 1500 },
  };
});
