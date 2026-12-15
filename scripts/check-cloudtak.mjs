#!/usr/bin/env node
// Opens CloudTAK from the team pages in a real browser, the way people do, and checks that its map
// comes up signed in with the access that was chosen.
//
//   node scripts/check-cloudtak.mjs
//
// To run at each new version of CloudTAK: the page that hands the session over
// (crates/server/src/cloudtak/open.js) leans on where CloudTAK's pages keep theirs, which no
// other test sees. It needs the stack in local mode with CLOUDTAK=on, Node 22 or later, and Chrome,
// Chromium or Edge (CHROME names another one). Nothing to install: it talks to the browser directly.
//
// It creates two virtual teams, opens CloudTAK with the access of the first, then of the second, then
// of the first again, and deletes them.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const env = Object.fromEntries(
  readFileSync(join(root, "deploy/.env"), "utf8")
    .split("\n")
    .filter((line) => /^[A-Z_]+=/.test(line))
    .map((line) => [line.slice(0, line.indexOf("=")), line.slice(line.indexOf("=") + 1)]),
);
const platform = process.env.TM_BASE_URL ?? env.PUBLIC_URL;
const cloudtak = env.CLOUDTAK_URL;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function check(condition, message) {
  if (!condition) throw new Error(message);
}

async function until(what, seconds, probe) {
  const deadline = Date.now() + seconds * 1000;
  for (;;) {
    const found = await probe().catch(() => undefined);
    if (found) return found;
    check(Date.now() < deadline, `${what}: nothing after ${seconds} s`);
    await sleep(300);
  }
}

/** The browser's own protocol, over its one WebSocket. */
class Browser {
  #socket;
  #next = 1;
  #waiting = new Map();

  static async start() {
    const found = [
      process.env.CHROME,
      "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
      "/Applications/Chromium.app/Contents/MacOS/Chromium",
      "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
      "/usr/bin/google-chrome",
      "/usr/bin/chromium",
      "/usr/bin/chromium-browser",
    ].find((path) => path && existsSync(path));
    check(found, "no Chrome, Chromium or Edge found: give its path in CHROME");
    const browser = new Browser();
    browser.profile = mkdtempSync(join(tmpdir(), "teamtak-cloudtak-"));
    browser.process = spawn(found, ["--headless=new", "--remote-debugging-port=0", "--no-first-run", `--user-data-dir=${browser.profile}`, "about:blank"], { stdio: "ignore" });
    const port = await until("the browser", 20, async () => readFileSync(join(browser.profile, "DevToolsActivePort"), "utf8"));
    const [number, path] = port.split("\n");
    browser.#socket = new WebSocket(`ws://127.0.0.1:${number}${path}`);
    await new Promise((resolve, reject) => {
      browser.#socket.onopen = resolve;
      browser.#socket.onerror = () => reject(new Error("the browser refused the connection"));
    });
    browser.#socket.onmessage = ({ data }) => {
      const { id, result, error } = JSON.parse(data);
      const waiting = browser.#waiting.get(id);
      browser.#waiting.delete(id);
      if (error) waiting?.reject(new Error(error.message));
      else waiting?.resolve(result);
    };
    return browser;
  }

  send(method, params = {}, sessionId = undefined) {
    const id = this.#next++;
    this.#socket.send(JSON.stringify({ id, method, params, sessionId }));
    return new Promise((resolve, reject) => this.#waiting.set(id, { resolve, reject }));
  }

  async pages() {
    return (await this.send("Target.getTargets")).targetInfos.filter((target) => target.type === "page");
  }

  async attach(targetId) {
    const { sessionId } = await this.send("Target.attachToTarget", { targetId, flatten: true });
    return new Page(this, targetId, sessionId);
  }

  async stop() {
    const gone = new Promise((resolve) => this.process.once("exit", resolve));
    this.process.kill();
    await gone;
    rmSync(this.profile, { recursive: true, force: true, maxRetries: 5 });
  }
}

class Page {
  constructor(browser, targetId, sessionId) {
    Object.assign(this, { browser, targetId, sessionId });
  }

  async goto(url) {
    await this.browser.send("Page.navigate", { url }, this.sessionId);
    // Without what follows the #, which the hand-over page takes out of the address.
    await until(url, 20, () => this.run(`document.readyState === "complete" && location.href.startsWith(${JSON.stringify(url.split("#")[0])})`));
  }

  /** The value of an expression in the page. Counts as the person's own action, so it may open a tab. */
  async run(expression) {
    const { result, exceptionDetails } = await this.browser.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true }, this.sessionId);
    check(!exceptionDetails, exceptionDetails?.exception?.description ?? exceptionDetails?.text);
    return result.value;
  }

  api(method, path, body) {
    const request = { method, headers: { "content-type": "application/json", "x-requested-with": "teamtak" }, body: body && JSON.stringify(body) };
    return this.run(`fetch(${JSON.stringify(`/api${path}`)}, ${JSON.stringify(request)}).then(async (r) => { if (!r.ok) throw new Error(${JSON.stringify(`${method} ${path}: `)} + r.status + " " + await r.text()); return r.json(); })`);
  }
}

/** What CloudTAK shows once its map is up, and whom it belongs to. */
const ARRIVED = `(async () => {
  const token = localStorage.getItem("CapacitorStorage.token");
  if (location.origin !== ${JSON.stringify(cloudtak)} || !token || !document.querySelector("canvas")) return null;
  const answer = await fetch("/api/marti/group?useCache=true", { headers: { authorization: "Bearer " + token } });
  if (!answer.ok) return null;
  const database = await new Promise((resolve, reject) => { const r = indexedDB.open("CloudTAK"); r.onsuccess = () => resolve(r.result); r.onerror = () => reject(r.error); });
  const stored = await new Promise((resolve, reject) => { const r = database.transaction("kv").objectStore("kv").get("username"); r.onsuccess = () => resolve(r.result?.value); r.onerror = () => reject(r.error); });
  database.close();
  if (!stored) return null;
  return { username: JSON.parse(atob(token.split(".")[1])).email, stored, channels: [...new Set((await answer.json()).data.map((g) => g.name))] };
})()`;

check(env.CLOUDTAK === "on" && env.MODE === "local", "the stack must be in local mode, with CLOUDTAK=on");
const output = execFileSync("docker", ["compose", "exec", "-T", "app", "teamtak", "grant-admin", "cloudtak-check@e2e.teamtak.test"], { cwd: join(root, "deploy"), encoding: "utf8" });
const code = output.match(/login code[^:]*: (\d+)/)[1];
const terms = JSON.parse(readFileSync(join(root, "web/src/locales/en/terms.json"), "utf8")).version;

const browser = await Browser.start();
const teams = [];
let page;
try {
  page = await browser.attach((await browser.pages())[0].targetId);
  await page.goto(platform);
  await page.api("POST", "/auth/verify", { email: "cloudtak-check@e2e.teamtak.test", code, terms_version: terms });
  for (const name of ["Check One", "Check Two"]) {
    const { team, access_id } = await page.api("POST", "/admin/teams", { name: `${name} ${Date.now().toString(36)}` });
    teams.push({ ...team, username: (await page.api("GET", `/accesses/${access_id}`)).username });
  }

  let tab;
  for (const team of [teams[0], teams[1], teams[0]]) {
    await page.goto(`${platform}/teams/${team.id}`);
    const button = `[...document.querySelectorAll("button")].find((b) => b.textContent.includes("CloudTAK"))`;
    await until("the button on the team page", 10, () => page.run(`!!${button}`));
    await page.run(`${button}.click()`);
    const target = await until("CloudTAK's tab", 10, async () => (await browser.pages()).find((t) => t.targetId !== page.targetId));
    check(!tab || tab.targetId === target.targetId, "CloudTAK opened in a second tab");
    tab ??= await browser.attach(target.targetId);
    const seen = await until(`the map of ${team.name}`, 60, async () => {
      const found = await tab.run(ARRIVED);
      return found?.username === team.username && found;
    });
    check(seen.stored === team.username, `the browser still holds the data of ${seen.stored}`);
    check(seen.channels.join() === team.slug, `channels: ${seen.channels}`);
    check((await browser.pages()).length === 2, "more tabs than the team page and CloudTAK");
    console.log(`ok - ${team.username} is on the map, in the channel ${seen.channels}`);
  }
  // Once signed in, CloudTAK stands on its own.
  await tab.run("location.reload()").catch(() => {});
  await sleep(1000);
  await until("the map after a reload", 60, async () => (await tab.run(ARRIVED))?.username === teams[0].username);
  console.log("ok - and still is after a reload");
  await tab.goto(`${cloudtak}/teamtak/open?lang=en#made-up`);
  await until("the page of an old link", 10, () => tab.run(`!document.querySelector('[data-state="expired"]').hidden`));
  console.log("ok - a link that already served says so");
} finally {
  for (const team of teams) await page.api("DELETE", `/teams/${team.id}`).catch((error) => console.error(error.message));
  await browser.stop();
}
