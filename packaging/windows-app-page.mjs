// Looks at the running app's page through WebView2's debugging port (Chrome
// DevTools Protocol) and takes a picture of it. The page must show what only
// the app's own backend can tell: this computer, and that there is no host
// for Windows.
//
//   bun packaging/windows-app-page.mjs <port> <screenshot.png>
import { writeFileSync } from "node:fs";

const [port, screenshot] = process.argv.slice(2);
const EXPECTED = /Sharing this computer works on Linux only|geht nur unter Linux/;
const deadline = Date.now() + 60_000;
const pause = () => new Promise((done) => setTimeout(done, 500));

async function page() {
  let pages = [];
  while (Date.now() < deadline) {
    pages = await fetch(`http://127.0.0.1:${port}/json`)
      .then((r) => r.json())
      .catch(() => []);
    const found = pages.find((p) => p.type === "page" && p.url.includes("tauri.localhost"));
    if (found) return found;
    await pause();
  }
  throw new Error(`the app shows no page: ${JSON.stringify(pages)}`);
}

const socket = new WebSocket((await page()).webSocketDebuggerUrl);
const waiting = new Map();
socket.onmessage = ({ data }) => {
  const { id, result, error } = JSON.parse(data);
  const answer = waiting.get(id);
  waiting.delete(id);
  if (error) answer?.reject(new Error(error.message));
  else answer?.resolve(result);
};
await new Promise((resolve, reject) => {
  socket.onopen = resolve;
  socket.onerror = () => reject(new Error("no connection to the page"));
});
let last = 0;
const call = (method, params = {}) =>
  new Promise((resolve, reject) => {
    last += 1;
    waiting.set(last, { resolve, reject });
    socket.send(JSON.stringify({ id: last, method, params }));
  });

let text = "";
while (!EXPECTED.test(text) && Date.now() < deadline) {
  await pause();
  const { result } = await call("Runtime.evaluate", { expression: "document.body.innerText" });
  text = result.value ?? "";
}
const { data } = await call("Page.captureScreenshot");
writeFileSync(screenshot, Buffer.from(data, "base64"));
console.log(text);
socket.close();
if (!EXPECTED.test(text)) {
  console.error("the page does not show this computer");
  process.exit(1);
}
