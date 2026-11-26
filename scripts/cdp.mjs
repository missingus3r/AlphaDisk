// Drives the app's WebView2 over the DevTools protocol (the app must run with `--cdp-port 9333`).
//   node scripts/cdp.mjs shot <png>
//   node scripts/cdp.mjs eval "<js>"
import { writeFileSync } from "node:fs";

const PORT = process.env.CDP_PORT ?? "9333";
const [cmd, arg] = process.argv.slice(2);

const targets = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json();
const page = targets.find((t) => t.type === "page");
if (!page) throw new Error("no page target on port " + PORT);

const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = () => rej(new Error("websocket error"));
});

let nextId = 1;
const pending = new Map();
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data);
  const p = pending.get(m.id);
  if (!p) return;
  pending.delete(m.id);
  m.error ? p.rej(new Error(m.error.message)) : p.res(m.result);
};
const send = (method, params = {}) =>
  new Promise((res, rej) => {
    const id = nextId++;
    pending.set(id, { res, rej });
    ws.send(JSON.stringify({ id, method, params }));
  });

try {
  if (cmd === "eval") {
    const r = await send("Runtime.evaluate", { expression: arg, returnByValue: true, awaitPromise: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    console.log(typeof r.result.value === "string" ? r.result.value : JSON.stringify(r.result.value));
  } else if (cmd === "shot") {
    if (!arg) throw new Error("usage: shot <png>");
    const r = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(arg, Buffer.from(r.data, "base64"));
    console.log("saved " + arg);
  } else {
    throw new Error('usage: cdp.mjs shot <png> | eval "<js>"');
  }
} finally {
  ws.close();
}
