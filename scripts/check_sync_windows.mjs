// Uses the installed Windows app as a person would, with syncing on, against a stand-in for the service on
// this computer. No account, no internet, and a data folder of its own. Windows only (it drives WebView2).
//   node scripts/check_sync_windows.mjs <path to kaizenotch.exe>     pictures in dist/sync
// (as an administrator WebView2 takes the port from the registry only: see .github/workflows/ci.yml)
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const exe = process.argv[2], out = "dist/sync/", data = mkdtempSync(join(tmpdir(), "kaizenotch-"));
const csv = join(data, "study_sessions.csv"), PORT = 8798, DEBUG = 9333;
mkdirSync(out, { recursive: true });
let failed = 0;
const check = (ok, what) => { console.log((ok ? "ok    " : "FAIL  ") + what); if (!ok) failed++; };
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, seconds) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(250)) { const v = await what(); if (v) return v; }
  return null;
}

// ---------- the stand-in: the same rules for a session as the real service ----------
const id = (n) => `${n.toString(16).toUpperCase().padStart(8, "0")}-0000-4000-8000-000000000000`;
const online = new Map(), asked = [];
let clock = Date.now() * 1000, down = false;
function keep(r) {
  const text = (v, least) => typeof v === "string" && v.length >= least && v.length <= 60 && !/[\x00-\x1f\x7f]/.test(v);
  const time = (v) => typeof v === "string" && /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(Z|[+-]\d\d:\d\d)$/.test(v);
  const mins = (v) => typeof v === "number" && v >= 0 && v <= 1440;
  if (!/^[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}$/.test(r.id) || !text(r.subject, 1) || !text(r.detail, 0) || !/^[^\s,"]{1,40}$/.test(r.category)
    || !mins(r.planned) || !mins(r.actual) || !time(r.started) || !time(r.ended) || typeof r.done !== "boolean") return false;
  online.set(r.id, { ...r, at: ++clock });
  return true;
}
const other = (n, more = {}) => ({ id: id(n), subject: "Study", detail: "", category: "academic", planned: 25, actual: 25, started: "2026-12-20T09:00:00+08:00", ended: "2026-12-20T09:25:00+08:00", done: true, ...more });
const server = createServer((req, res) => {
  let body = "";
  req.on("data", (d) => { body += d; }).on("end", () => {
    const say = (what, status = 200) => { res.writeHead(status, { "Content-Type": "application/json" }); res.end(JSON.stringify(what)); };
    const url = new URL(req.url, "http://x"), route = `${req.method} ${url.pathname}`;
    asked.push(route);
    if (down) return req.socket.destroy();
    if (req.headers["x-amz-target"]) return say({ AuthenticationResult: { AccessToken: "key", RefreshToken: "r".repeat(1800), ExpiresIn: 3600 } });
    if (req.headers.authorization !== "Bearer key") return say({}, 401);
    if (route === "GET /people/me") return say({ username: "sync_test", show: false });
    if (route === "GET /people") return say({ people: [], now: Math.floor(Date.now() / 1000) });
    if (route === "GET /sessions") {
      const since = +url.searchParams.get("since"), all = [...online.values()].filter((r) => r.at > since).sort((a, b) => a.at - b.at), rows = all.slice(0, 3);
      return say({ account: "a1", rows: rows.map(({ at, ...r }) => r), cursor: rows.length ? rows.at(-1).at : since, more: all.length > 3 });
    }
    if (route === "PUT /sessions") return say({ refused: JSON.parse(body).rows.filter((r) => !keep(r)).map((r) => r.id) });
    if (route === "DELETE /sessions") { online.clear(); return say({ ok: true }); }
    say({});
  });
});
await new Promise((r) => server.listen(PORT, "127.0.0.1", r));

// ---------- the app ----------
let page = null;
async function start() {
  spawn(exe, [], { detached: true, stdio: "ignore", env: { ...process.env, KAIZENOTCH_DATA: data, KAIZENOTCH_API: `http://127.0.0.1:${PORT}`, KAIZENOTCH_SIGNIN: `http://127.0.0.1:${PORT}`,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${DEBUG}` } }).unref();
  const target = await until(() => fetch(`http://127.0.0.1:${DEBUG}/json`).then((r) => r.json()).then((l) => l.find((t) => t.type === "page" && t.url.includes("index.html"))).catch(() => null), 60);
  if (!target) {
    const tell = (c) => { try { return execFileSync("powershell", ["-NoProfile", "-Command", c]).toString().trim().slice(0, 6000); } catch (e) { return String(e); } };
    console.log("pages:", await fetch(`http://127.0.0.1:${DEBUG}/json`).then((r) => r.text()).catch((e) => String(e.cause || e)));
    console.log(tell("Get-CimInstance Win32_Process | ? { $_.Name -match 'kaizenotch|msedgewebview2' } | % { \"$($_.ProcessId) $($_.ParentProcessId) $($_.CommandLine)\" }"));
    console.log(tell(`Get-ChildItem '${data}' | Select-Object Name,Length | Out-String; Get-Content '${join(data, "speed.jsonl")}' -Tail 5`));
    throw new Error("the app's page could not be reached");
  }
  const ws = new WebSocket(target.webSocketDebuggerUrl), waiting = new Map();
  await new Promise((r, no) => { ws.onopen = r; ws.onerror = no; });
  let n = 0;
  ws.onmessage = (e) => { const m = JSON.parse(e.data); if (waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id); } };
  const send = (method, params = {}) => new Promise((r) => { waiting.set(++n, r); ws.send(JSON.stringify({ id: n, method, params })); });
  page = {
    run: async (expression) => { const m = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }); if (m.result?.exceptionDetails) throw new Error(expression + ": " + JSON.stringify(m.result.exceptionDetails.exception)); return m.result?.result?.value; },
    shot: async (name) => { const m = await send("Page.captureScreenshot"); if (m.result) writeFileSync(`${out}${name}.png`, Buffer.from(m.result.data, "base64")); },
    close: () => ws.close(),
  };
  await until(() => page.run("typeof S === 'object' && S.subjects.length > 0"), 20);
}
async function quit() { page.close(); try { execFileSync("taskkill", ["/IM", "kaizenotch.exe", "/F", "/T"], { stdio: "ignore" }); } catch {} await wait(1500); }
const click = async (sel) => { const there = await until(() => page.run(`!!document.querySelector(${JSON.stringify(sel)})`), 10); if (!there) throw new Error("not on the page: " + sel); await page.run(`document.querySelector(${JSON.stringify(sel)}).click()`); await wait(300); };
const words = () => page.run(`document.querySelector("#panel").innerText`);
// The account's form, from wherever the panel is
async function accountForm() {
  await page.run("ui.people = false; ui.menu = false; openPanel()"); await wait(500);
  if (!await page.run(`!!document.querySelector("#more")`)) await click('[data-act="more"]');
  await click('#more [data-act="people"]');
  if (await page.run("account.signedIn")) await click('.links [data-act="people"]');
}
const ids = () => (readFileSync(csv, "utf8").match(/^\uFEFF?[0-9A-Fa-f]{8}-[0-9A-Fa-f-]{27}(?=,)/gm) || []).map((x) => x.toUpperCase());
const once = (l) => new Set(l).size === l.length;
const has = (l, ...ns) => ns.every((n) => l.includes(id(n)));

try {
  // a file as an editor on Windows saves it: a mark at the start, \r\n, and names with other letters and commas
  const mine = "\uFEFF" + ["id,subject,planned_min,actual_min,started_at,ended_at,completed,category,detail",
    `${id(1)},"Study",25.0,25.0,2026-12-01T09:00:00+08:00,2026-12-01T09:25:00+08:00,1,academic,`,
    `${id(2)},"Kopi, café ☕ ""pagi""",20.0,12.3,2026-12-02T09:00:00+08:00,2026-12-02T09:12:18+08:00,0,personal,`,
    `${id(3)},"Pray",5.0,5.0,2026-12-03T05:58:00+08:00,2026-12-03T06:03:00+08:00,1,soul,"Subuh"`].join("\r\n") + "\r\n";
  writeFileSync(csv, mine);
  for (const n of [101, 102, 103, 104, 105, 106]) keep(other(n));                                   // two pages
  keep(other(107, { subject: 'SQL, "joins" ☕', category: "c-project" })); keep(other(1));           // from a Mac; and one that is here too

  await start();
  await accountForm();
  await page.run(`(() => { for (const [k, v] of [["acName", "sync_test"], ["acPass", "Right-pass1"]]) { const e = document.getElementById(k); e.value = v; e.dispatchEvent(new Event("input", { bubbles: true })); } })()`);
  await click('[data-act="aclogin"]');
  check(await until(() => page.run("account.signedIn"), 15), "logged in; the key is in Windows' credential store");
  await wait(1500);
  check(!asked.some((r) => r.endsWith("/sessions")), "syncing is off at first: nothing was asked or sent");
  await accountForm();
  check((await words()).includes("Sync my sessions"), "the switch is in the account's form"); await page.shot("1-off");

  // another program has the file open, as Excel does: nothing may be lost or half written
  const holder = spawn("powershell", ["-NoProfile", "-Command", `$f=[IO.File]::Open('${csv}','Open','ReadWrite','Read'); 'held'; [Console]::In.ReadLine()|Out-Null; $f.Close()`]);
  await new Promise((r) => holder.stdout.once("data", r));
  await click("#syncOn");
  const why = await until(() => page.run("sync.problem"), 20);
  check(/Could not save/.test(why || ""), "with the file open in another program it says so: " + why); await page.shot("2-file-in-use");
  check(readFileSync(csv, "utf8") === mine, "and the file is as it was");
  holder.stdin.write("\n");
  await new Promise((r) => holder.once("exit", r));
  const begun = Date.now();
  check(await until(() => ids().length === 10, 110), `closed again, it goes on by itself (after ${Math.round((Date.now() - begun) / 1000)} s)`);

  check(once(ids()) && has(ids(), 1, 2, 3, 101, 102, 103, 104, 105, 106, 107), "every session of both sides is here, once");
  check(readFileSync(csv, "utf8").startsWith(mine), "the rows that were here are unchanged");
  check(readFileSync(join(data, "study_sessions.before-sync.csv"), "utf8") === mine, "a copy of the file from before was kept");
  await until(() => online.size === 10, 10);
  check(online.size === 10 && online.get(id(2))?.subject === 'Kopi, café ☕ "pagi"' && online.get(id(3))?.detail === "Subuh", "this computer's sessions are online, letters and commas right");
  check(await until(async () => (await words()).includes("Synced just now"), 10), "the form says it is synced"); await page.shot("3-synced");

  // a new session goes out at once
  const had = online.size;
  await page.run(`invoke("log_session", { session: { subject: "Study", category: "academic", detail: null, plannedMin: 25, actualMin: 25, startedAt: new Date(Date.now() - 1500000).toISOString(), endedAt: new Date().toISOString(), completed: true } })`);
  check(await until(() => online.size === had + 1, 10), "a finished session is online within seconds");

  // closed and opened again: still logged in, still on, and what came meanwhile is fetched
  await quit();
  keep(other(108, { subject: "Phone session" }));
  await start();
  check(await until(() => has(ids(), 108), 30), "after a restart it fetches what another device sent");
  check(ids().length === 12 && once(ids()) && online.size === 12, "and nothing is there twice, here or online");
  check(await page.run("invoke('get_state').then((s) => s.todayMinutes.Study)") === 25, "today's minutes are right");

  // no internet: it says so, sessions are still kept, and go out later
  await quit(); down = true; await start(); await accountForm();
  check(await until(() => page.run("invoke('sync_info').then((s) => s.problem)"), 40), "without the service it says there is a problem");
  await page.run(`invoke("log_session", { session: { subject: "Walk", category: "health", detail: null, plannedMin: 20, actualMin: 20, startedAt: new Date(Date.now() - 1200000).toISOString(), endedAt: new Date().toISOString(), completed: true } })`);
  check(ids().length === 13, "a session finished meanwhile is kept here"); await page.shot("4-no-service");
  down = false;
  check(await until(() => online.size === 13, 110), "and goes online by itself when the service is back");

  // off, and the copy online deleted
  await quit(); await start(); await accountForm();
  await until(() => page.run("sync.on && !sync.busy"), 15);
  await click("#syncOn"); await page.shot("5-off-ask"); await click('[data-act="syncforget"]');
  check(await until(() => online.size === 0, 10) && ids().length === 13, "switched off: the copy online is gone, everything here stays");
  const before = asked.filter((r) => r.endsWith("/sessions")).length;
  await wait(35000);
  check(asked.filter((r) => r.endsWith("/sessions")).length === before && !await page.run("sync.on"), "and nothing is asked or sent any more");
  await accountForm(); await click('[data-act="aclogout"]'); // (and the key is taken out of the credential store)
  check(await until(() => page.run("!account.signedIn"), 10), "logged out");
} catch (e) {
  check(false, String(e.stack || e));
  if (page) await page.shot("stopped-here").catch(() => {});
}
if (existsSync(csv) && failed) console.log(readFileSync(csv, "utf8"), await page?.run("JSON.stringify([sync, ui.acct && ui.acct.problem, account])").catch(() => ""));
if (page) await quit();
server.close();
console.log(failed ? `${failed} failed` : "all fine");
process.exit(failed ? 1 : 0);
