// KaizeNotch page: the pill, the panel and the timer.
// Rust (src-tauri) owns the files, the report, sharing, the window and the tray; this page owns what
// is on screen and the running session. Same behaviour as StudyNotch on the Mac:
//   tap a tile      start a pomodoro (activities with choices ask which one first: Pray -> Asar)
//   ✓ on a habit    "already did it": logs a finished session ending now, no timer
//   pencil          edit name, length, break, tab, choices, habit or time only
//   + beside tabs   add your own category
//   the three dots  prayer times, sharing, People, Start with Windows, updates, quit
"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// ---------- state ----------
let S = { subjects: [], categories: [], todayMinutes: {}, todayDone: [], prayer: null, autostart: { available: false } };
const ui = {
  open: false, tab: "academic",
  adding: false, newName: "", addProblem: "",
  addingCat: false, catName: "", catProblem: "",
  editing: null, edit: {}, editProblem: "",
  asking: null, askProblem: "",         // the "Delete X?" question: what it is about (a key of QUESTIONS)
  menu: false,                          // the three dots at the foot are open
  choosing: null, choosingTick: false,
  flash: null, problem: "",
  sharing: false, quitting: false,
  praying: false, pray: {}, prayProblem: "",
  startup: false, startupProblem: "",   // the start-with-Windows form (in the menu behind the three dots)
  nudgeTo: null,                        // the person tapped in the People list: their row shows the messages to send
  nine: null,                           // the 9router form: { address, password, problem, busy }
  people: false,                        // the People form: log in or sign up, then the list
  acct: { mode: "login", name: "", email: "", password: "", code: "", problem: "", note: "", busy: false, sure: false, stuck: false },
};
let sync = { on: false, last: 0, problem: null, busy: false };       // from Rust: sessions on my other devices
let account = { available: false, signedIn: false, show: false };   // from Rust: signedIn, username, show
let people = null, peopleProblem = "", peopleSkew = 0;              // the list, and the server's clock minus ours (seconds)
let share = { available: false, state: "off" };   // from Rust: state off | working | on, url, updated, error
let nine = { connected: false, quotas: [] };      // from Rust: AI quota from the owner's own 9router
let run = null;    // { name, detail, category, planned, startedAt, endAt, remaining, paused }
let rest = null;   // { name, endAt, remaining, paused }
let collapseTimer = null;
let lastHeight = 0;
let update = null;   // a newer version's number, when GitHub has one
let checking = false;   // the owner pressed the version to check for an update

const MAX_NAME = 24;
const $ = (sel) => document.querySelector(sel);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const cat = (key) => S.categories.find((c) => c.key === key) || S.categories[0] || { key, label: key, color: "#888" };
const setAll = (sel, text) => document.querySelectorAll(sel).forEach((el) => { el.textContent = text; });
const subjectNamed = (name) => S.subjects.find((s) => s.name === name);
const doneSet = () => new Set(S.todayDone);

const ICON = {
  play: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.5v11l9-5.5z" fill="currentColor"/></svg>',
  pause: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2h3v12H4zM9 2h3v12H9z" fill="currentColor"/></svg>',
  stop: '<svg viewBox="0 0 16 16" aria-hidden="true"><rect x="3" y="3" width="10" height="10" rx="2" fill="currentColor"/></svg>',
  skip: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 2.5v11l7-5.5zM11 2.5h2.5v11H11z" fill="currentColor"/></svg>',
  check: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8.5l3.2 3.2L13 5" stroke="currentColor" stroke-width="2.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  pencil: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.5 13.5l.6-3 7.6-7.6 2.4 2.4-7.6 7.6zM9.6 4l2.4 2.4" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linejoin="round"/></svg>',
  cup: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 6h8v3.5A3.5 3.5 0 0 1 7.5 13h-1A3.5 3.5 0 0 1 3 9.5zM11 7h1a1.8 1.8 0 0 1 0 3.6h-1M5.5 2v2M8.5 2v2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  plus: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3v10M3 8h10" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
  share: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 10V2.5M5 5l3-3 3 3M3.5 8.5V13h9V8.5" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  chart: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 13V8.5M8 13V3M13 13V6" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
  bell: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.8a4 4 0 0 0-4 4v2.6L2.8 11h10.4L12 8.4V5.8a4 4 0 0 0-4-4zM6.5 12.5a1.5 1.5 0 0 0 3 0" fill="currentColor"/></svg>',
  close: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>',
  spark: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6.4 3.2l1.3 3.5 3.5 1.3-3.5 1.3-1.3 3.5-1.3-3.5L1.6 8l3.5-1.3zM12.2 1.4l.7 1.7 1.7.7-1.7.7-.7 1.7-.7-1.7-1.7-.7 1.7-.7zM12.4 10.6l.5 1.3 1.3.5-1.3.5-.5 1.3-.5-1.3-1.3-.5 1.3-.5z" fill="currentColor"/></svg>',
  gauge: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.6 12.2a6 6 0 1 1 10.8 0M8 9.6l2.6-3.4" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/><circle cx="8" cy="9.8" r="1.3" fill="currentColor"/></svg>',
  warn: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2.2L14.6 13.6H1.4zM8 6.6v3.2M8 11.6v.2" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  more: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M3 8h0M8 8h0M13 8h0" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"/></svg>',
  grip: '<svg viewBox="0 0 5 11" aria-hidden="true"><path d="M1 1.5h0M4 1.5h0M1 5.5h0M4 5.5h0M1 9.5h0M4 9.5h0" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/></svg>',
  update: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2.5v8M4.8 7.5L8 10.7l3.2-3.2M3 13.5h10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>',
  power: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 1.8v5.4M4.7 4A5.2 5.2 0 1 0 11.3 4" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"/></svg>',
};

// One small picture per category (the names come with the categories: book, walk, moon, drop, star...)
const CAT_ICON = {
  book: '<path d="M8 4.3C6.8 3.4 5 3 2.5 3v9c2.5 0 4.3.4 5.5 1.3 1.2-.9 3-1.3 5.5-1.3V3C11 3 9.2 3.4 8 4.3zM8 4.3v9" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>',
  walk: '<circle cx="9.6" cy="2.9" r="1.5" fill="currentColor"/><path d="M9.1 5.9L6.2 7.3l-.6 2.4M9.1 5.9l.9 3.4 2.6 1.1M10 9.3l-1.6 2.6-3 1.4M10 9.3l1.5 4.2" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>',
  moon: '<path d="M12.8 9.9A5.6 5.6 0 0 1 6.1 3.2a5.6 5.6 0 1 0 6.7 6.7z" fill="currentColor"/>',
  drop: '<path d="M8 1.8S3.8 6.6 3.8 9.6a4.2 4.2 0 0 0 8.4 0C12.2 6.6 8 1.8 8 1.8z" fill="currentColor"/>',
  star: '<path d="M8 1.8l1.9 3.9 4.3.6-3.1 3 .8 4.3L8 11.5l-3.9 2.1.8-4.3-3.1-3 4.3-.6z" fill="currentColor"/>',
  flame: '<path d="M8 1.5c.5 2.5 3.6 4 3.6 7.4a3.6 3.6 0 0 1-7.2 0c0-1.4.8-2.5 1.5-3.2.2 1 .7 1.6 1.2 1.7C7 5.9 7 3.5 8 1.5z" fill="currentColor"/>',
  leaf: '<path d="M13.2 2.8C7 2.8 3.4 5.9 3.4 10c0 1 .3 1.8.7 2.4 1.8-3.9 4.4-5.9 6.9-6.9-2.2 1.5-4.5 4-5.7 7.5.5.2 1.1.3 1.8.3 4 0 6.1-4 6.1-10.5z" fill="currentColor"/>',
  heart: '<path d="M8 13.6S2.4 10.1 2.4 6.2A3.1 3.1 0 0 1 8 4.5a3.1 3.1 0 0 1 5.6 1.7c0 3.9-5.6 7.4-5.6 7.4z" fill="currentColor"/>',
  bolt: '<path d="M9.2 1.5L3.6 9h3.9l-.9 5.5L12.4 7H8.4z" fill="currentColor"/>',
  music: '<path d="M6 12.4a1.8 1.8 0 1 1-1.1-1.6V3.6l7.1-1.6v8.4a1.8 1.8 0 1 1-1.1-1.6V5L6 6.1z" fill="currentColor"/>',
};
const MOON = `<svg viewBox="0 0 16 16" aria-hidden="true">${CAT_ICON.moon}</svg>`;
const GOLD = "var(--gold)", PAUSED = "var(--grey)";
const catIcon = (key) => `<svg viewBox="0 0 16 16" aria-hidden="true">${CAT_ICON[cat(key).icon] || CAT_ICON.star}</svg>`;
// Each activity has its own colour, the same one StudyNotch gives it on the Mac: the name is hashed
// to a hue (so it is stable, and "SQL" is the same colour on both), at full, light saturation.
function accent(name) {
  let sum = 0;
  for (const ch of String(name)) sum = (sum * 31 + ch.codePointAt(0)) & 0xffff;
  return `hsl(${sum % 360} 100% 70%)`;
}
// ---------- helpers ----------
function clock(sec) {
  const s = Math.max(0, Math.ceil(sec));
  return String(Math.floor(s / 60)).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0");
}
function timeLabel(min) {
  const m = min || 0;
  return m < 60 ? Math.round(m) + "m" : (m / 60).toFixed(1) + "h";
}
function todayTotal() {
  return Object.values(S.todayMinutes).reduce((a, b) => a + b, 0);
}
// How close the pomodoro is to its end: last 20% = soon, last minute (or 10%) = final
function urgency() {
  if (!run || run.paused) return "calm";
  const total = run.planned * 60;
  if (run.remaining <= Math.min(60, total * 0.1)) return "final";
  if (run.remaining <= total * 0.2) return "soon";
  return "calm";
}
// A habit tile counts as done today: every choice done (or any one, for sunnah-style), or its minutes reached
function doneToday(s) {
  const d = doneSet();
  if (s.options && s.options.length) {
    const n = s.options.filter((o) => d.has(s.name + "|" + o)).length;
    return s.needsAll ? n === s.options.length : n > 0;
  }
  return (S.todayMinutes[s.name] || 0) >= s.minutes;
}
let audio = null;
function chime(high) {
  try {
    const ctx = audio || (audio = new AudioContext());
    if (ctx.state === "suspended") ctx.resume();
    [0, 0.12].forEach((t, i) => {
      const o = ctx.createOscillator(), g = ctx.createGain();
      o.frequency.value = (high ? 880 : 660) * (i ? 1.5 : 1);
      g.gain.setValueAtTime(0.0001, ctx.currentTime + t);
      g.gain.exponentialRampToValueAtTime(0.18, ctx.currentTime + t + 0.02);
      g.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + t + 0.5);
      o.connect(g).connect(ctx.destination);
      o.start(ctx.currentTime + t);
      o.stop(ctx.currentTime + t + 0.55);
    });
  } catch (_) { /* no audio device: stay quiet */ }
}
function flash(text, seconds = 6) {
  ui.flash = text;
  render();
  setTimeout(() => { if (ui.flash === text) { ui.flash = null; render(); } }, seconds * 1000);
}
async function call(cmd, args) {
  try {
    ui.problem = "";
    return await invoke(cmd, args);
  } catch (e) {
    ui.problem = String(e);
    render();
    throw e;
  }
}

// ---------- prayer times ----------
// Rust works the times out from the place the owner chose (S.prayer.times: today's and tomorrow's).
// Ten minutes before one, the pill counts down to it; at the time it says "Now" for a while. It goes
// away when that prayer is ticked, started, or closed with the x.
const PRAY_NOW_MINUTES = 15;
let prayDismissed = "";            // the reminder the owner closed ("Asar|<its moment>")
// The activity whose choices hold this prayer (Pray -> Asar), so it can be started or ticked
function prayerActivity(name) {
  const n = name.toLowerCase();
  for (const s of S.subjects) {
    const option = (s.options || []).find((o) => o.toLowerCase() === n);
    if (option) return { s, option };
  }
  return null;
}
function reminder() {
  const P = S.prayer;
  if (!P || !P.settings.enabled) return null;
  const now = Date.now(), before = P.remindMinutes * 60000, done = doneSet();
  for (const t of P.times) {
    const left = t.at - now;
    if (left > before || left < -PRAY_NOW_MINUTES * 60000) continue;
    const key = t.name + "|" + t.at;
    if (key === prayDismissed) continue;
    const hit = prayerActivity(t.name);
    if (hit && t.day === 0 && done.has(hit.s.name + "|" + hit.option)) continue;
    return { name: t.name, label: t.label, left: left / 1000, phase: left > 0 ? "soon" : "now", key, hit, total: before / 1000 };
  }
  return null;
}
// The next prayer still to come, for the foot of the panel ("Asar 16:30")
function nextPrayer() {
  const P = S.prayer;
  return P && P.settings.enabled ? P.times.find((t) => t.at > Date.now()) : null;
}
// Once a second: show or hide the reminder when its moment comes, and keep its countdown moving
let lastPray = "";
setInterval(() => {
  const rem = reminder(), k = rem ? rem.key + ":" + rem.phase : "";
  if (k !== lastPray) {
    lastPray = k;
    if (rem) chime(rem.phase === "now");     // once ten minutes before, once at the time
    render();
    return;
  }
  if (!rem || rem.phase !== "soon") return;
  setAll("[data-prayclock]", clock(rem.left));
}, 1000);

// ---------- the timer ----------
function start(s, detail = null) {
  ui.choosing = null;
  if (run) stop(false);
  if (rest) endBreak(false);
  const planned = s.minutes;
  run = { name: s.name, detail, category: s.category, planned, startedAt: new Date(), endAt: Date.now() + planned * 60000, remaining: planned * 60, paused: false };
  render();
}

async function stop(completed) {
  if (!run) return;
  const r = run;
  run = null;
  const actual = completed ? r.planned : (r.planned * 60 - r.remaining) / 60;
  const label = r.detail ? `${r.name} · ${r.detail}` : r.name;
  render();
  S = await call("log_session", { session: {
    subject: r.name, category: r.category, detail: r.detail, plannedMin: r.planned, actualMin: Math.round(actual * 10) / 10,
    startedAt: r.startedAt.toISOString(), endedAt: new Date().toISOString(), completed,
  } });
  if (completed) {
    chime(false);
    const s = subjectNamed(r.name);
    const brk = s ? s.breakMinutes : 5;
    if (brk > 0 && !run) rest = { name: r.name, endAt: Date.now() + brk * 60000, remaining: brk * 60, total: brk * 60, paused: false };
    else flash("✓ " + label);
  }
  render();
}

function endBreak(finished) {
  if (!rest) return;
  rest = null;
  if (finished) { chime(true); flash("Break over: pick the next one", 8); }
  render();
}

function togglePause() {
  const t = run || rest;
  if (!t) return;
  if (t.paused) { t.endAt = Date.now() + t.remaining * 1000; t.paused = false; } else { t.paused = true; }
  render();
}

// ✓ on a habit: log a finished session of its full length, ending now
async function checkIn(s, detail = null) {
  ui.choosing = null;
  ui.choosingTick = false;
  const end = new Date();
  // A tick counts for the day it is ticked. Just after midnight, "started 20 minutes ago" would be
  // yesterday and today's dot would stay empty, so the start never goes back past midnight.
  const midnight = new Date(end); midnight.setHours(0, 0, 0, 0);
  const begin = new Date(Math.max(end - s.minutes * 60000, midnight));
  S = await call("log_session", { session: {
    subject: s.name, category: s.category, detail, plannedMin: s.minutes, actualMin: s.minutes,
    startedAt: begin.toISOString(), endedAt: end.toISOString(), completed: true,
  } });
  chime(false);
  flash("✓ " + (detail ? `${s.name} · ${detail}` : s.name));
}

setInterval(() => {
  const t = run || rest;
  if (!t || t.paused) return;
  t.remaining = Math.max(0, (t.endAt - Date.now()) / 1000);
  if (t.remaining <= 0) { if (run) stop(true).catch(() => {}); else endBreak(true); return; }
  renderClockOnly();
}, 250);

// ---------- edits ----------
function typing() { return ui.picking || !!ui.asking || writingNudge() || ui.adding || ui.addingCat || ui.editing !== null || ui.sharing || ui.quitting || ui.praying || ui.startup || ui.people || writingNine(); }
// The 9router form keeps the panel open, except an offer that nobody has touched yet
function writingNine() { const e = ui.nine; return !!e && (!e.offer || e.busy || !!e.password || ["aiAddr", "aiPass"].includes(document.activeElement && document.activeElement.id)); }

async function saveSubjects(list) {
  S = await call("save_subjects", { subjects: list });
  render();
}

async function addSubject() {
  const name = ui.newName.trim().slice(0, MAX_NAME);
  ui.addProblem = !name ? "Type a name first" : S.subjects.some((s) => s.name.toLowerCase() === name.toLowerCase()) ? name + " is already an activity" : "";
  if (ui.addProblem) { render(); return; }
  ui.adding = false;
  ui.newName = "";
  // options / needsAll / isHabit left out: Rust fills the defaults (Pray -> the five prayers)
  await saveSubjects([...S.subjects, { name, minutes: 25, breakMinutes: 5, category: ui.tab }]);
}

function beginEdit(s) {
  ui.adding = false;
  ui.editProblem = "";
  ui.editing = s.name;
  ui.edit = { name: s.name, minutes: s.minutes, breakMinutes: s.breakMinutes, category: s.category, options: (s.options || []).join(", "), isHabit: s.isHabit };
  render();
  focusFirstInput();
}

async function saveEdit() {
  const e = ui.edit, original = ui.editing;
  const list = S.subjects.map((s) => ({ ...s }));
  const s = list.find((x) => x.name === original);
  if (!s) return cancelEdit();
  const name = e.name.trim().slice(0, MAX_NAME);
  ui.editProblem = !name ? "Type a name first" : list.some((x) => x !== s && x.name.toLowerCase() === name.toLowerCase()) ? name + " is already an activity" : "";
  if (ui.editProblem) { render(); return; }
  s.name = name;
  s.minutes = Math.max(1, Math.min(180, Math.round(e.minutes)));
  s.breakMinutes = Math.max(0, Math.min(60, Math.round(e.breakMinutes)));
  s.category = e.category;
  s.isHabit = e.category !== "academic" && e.isHabit;
  const seen = new Set();
  s.options = e.options.split(",").map((o) => o.trim().slice(0, 14))
    .filter((o) => o && !seen.has(o.toLowerCase()) && seen.add(o.toLowerCase())).slice(0, 8);
  ui.tab = e.category;
  ui.editing = null;
  await saveSubjects(list);
}

function cancelEdit() { ui.menu = false; ui.asking = null; ui.askProblem = ui.addProblem = ui.editProblem = ""; ui.newName = ""; ui.editing = null; ui.adding = false; ui.addingCat = false; ui.sharing = false; ui.quitting = false; ui.praying = false; ui.startup = false; ui.people = false; ui.nine = null; ui.nudgeTo = null; ui.nudgeText = ""; ui.picking = false; ui.acct.password = ""; ui.acct.sure = false; ui.acct.newName = null; ui.catProblem = ""; ui.prayProblem = ""; ui.startupProblem = ""; render(); }

async function removeSubject(name) {
  ui.editing = ui.asking = null;
  await saveSubjects(S.subjects.filter((s) => s.name !== name));
}

async function addCategory() {
  try {
    S = await invoke("add_category", { name: ui.catName });
    const custom = S.categories.filter((c) => !c.builtIn);
    ui.tab = custom[custom.length - 1].key;
    ui.addingCat = false;
    ui.catName = "";
    ui.catProblem = "";
  } catch (e) {
    ui.catProblem = String(e);
  }
  render();
}

async function removeCategory(key) {
  try {
    S = await invoke("remove_category", { key });
    ui.tab = "academic";
    ui.asking = null;
  } catch (e) {
    ui.askProblem = String(e);
  }
  render();
}

// ---------- drawing ----------
// The row says the same in the closed pill and at the top of the open panel: the activity in one oval on
// the left; the clock in another on the right, and a prayer that is near beside it. White while calm,
// orange near the end, red in the last minute, blue on a break; paused is a cool grey with a pause sign.
const oval = (inner, tint, cls = "", title = "") => `<span class="oval ${cls}" style="--t:${tint}"${title ? ` title="${esc(title)}"` : ""}>${inner}</span>`;
const ic = (svg) => `<span class="ic">${svg}</span>`;
const named = (text) => `<span class="name">${esc(text)}</span>`;
function activityOval() {
  const t = run || rest;
  if (rest && !run) return oval(ic(ICON.cup) + named("Break"), t.paused ? PAUSED : "var(--blue)", "", "Break after " + rest.name);
  const label = run.detail ? `${run.name} · ${run.detail}` : run.name;
  return oval(ic(catIcon(run.category)) + named(label), t.paused ? PAUSED : accent(run.name), "", `${label}, ${run.planned} min`);
}
function clockTint() {
  const t = run || rest;
  return t.paused ? PAUSED : !run ? "var(--blue)" : { calm: "#fff", soon: "var(--orange)", final: "var(--red)" }[urgency()];
}
function clockOval() {
  const t = run || rest;
  return oval(`${t.paused ? ic(ICON.pause) : ""}<span class="clock" data-clock>${clock(t.remaining)}</span>`, clockTint(), "keep ink", t.paused ? "Paused" : "Time left");
}
const prayerTime = (rem) => rem.phase === "soon" ? `<span class="clock" data-prayclock>${clock(rem.left)}</span>` : "Now";

let lastPill = "";
// The grip at the pill's left end: hold it to move the pill without opening the panel
const GRIP = `<span class="grip" data-drag title="Drag to move · double-click to put it back at the top centre">${ICON.grip}</span>`;
function pillHTML() {
  const t = run || rest, rem = reminder(), q = nine.onPill;
  const sides = (left, right) => `<span class="side">${left}</span>${right ? `<span class="side end">${right}</span>` : ""}`;
  // what is said once (a nudge, a notice) takes the activity's place; a running clock always stays
  const right = t ? clockOval() + (rem ? oval(ic(MOON) + `<span>${esc(rem.name)}</span>` + prayerTime(rem), GOLD, "keep ink", `${rem.name} ${rem.label}`) : "") : "";
  if (nudge) {
    const text = nudge.text || NUDGES[nudge.kind] || NUDGES[0];
    return sides(oval(ic(ICON.bell) + named(`${nudge.from}: ${text}`), "var(--blue)", "", `${nudge.from}: ${text}`), right);
  }
  if (ui.flash) {
    const f = ui.flash, tick = f.startsWith("✓ "), over = f.startsWith("Break over");
    if (tick) return sides(oval(ic(ICON.check) + named(f.slice(2)), "var(--green)", "", f), right || oval("Done", "var(--green)", "keep ink"));
    if (over) return sides(oval(ic(ICON.bell) + named("Break over"), "var(--blue)"), right || oval("Pick one", "var(--blue)", "keep ink"));
    return sides(oval(named(f), "#fff", "", f), right);
  }
  if (t) return sides(activityOval() + (q ? oval(quotaIcon(q) + `<span>${esc(q.value)}</span>`, levelColor(q.left), "keep ink", `${q.label}: ${q.value} left`) : ""), right);
  if (rem) return sides(oval(ic(MOON) + named(rem.name), GOLD, "", `${rem.name} ${rem.label}`), oval(prayerTime(rem), GOLD, "keep ink"));
  const up = update ? `<span class="updot" role="img" aria-label="Update" title="v${esc(update)} is out">↑</span>` : "";
  // nothing else going on: the AI limit closest to running out (or the account the owner picked)
  if (q) return sides(oval(quotaIcon(q) + named(q.label), AI_TINT, "", q.label) + up, oval(esc(q.value), levelColor(q.left), "keep ink", `${q.value} left`));
  return sides(`<span class="idlename">KaizeNotch</span>${up}`, `<span class="idletotal">${timeLabel(todayTotal())} today</span>`);
}
function renderPill() {
  if (nudge && Date.now() > nudge.until) nudge = null;
  const html = pillHTML(), key = html.replace(/>\d+:\d\d</g, "><");
  // rebuilt only when what it shows changed; otherwise only the digits
  if (key !== lastPill) { $("#pill").innerHTML = GRIP + html; lastPill = key; } else moveClocks();
  syncGlow();
  syncPillWidth();
}
function moveClocks() {
  const t = run || rest, rem = reminder();
  if (t) setAll("[data-clock]", clock(t.remaining));
  if (rem) setAll("[data-prayclock]", clock(rem.left));
}

// The pill is as wide as what it says, up to the panel's width (a longer name ends in "…").
// Growing: the window gets room first, then the shape widens. Shrinking: the other way round.
const PILL_MIN = 120;
let pillW = 0, widthToken = 0;
const pillSize = () => ({ expanded: false, width: pillW, glow: glowRoom });
function syncPillWidth() {
  const pill = $("#pill");
  pill.classList.add("measure");
  const want = Math.max(PILL_MIN, Math.min(PANEL_W, pill.offsetWidth + 1));
  pill.classList.remove("measure");
  if (want === pillW) return;
  const growing = want > pillW, mine = ++widthToken, shape = () => $("#notch").style.setProperty("--pw", want + "px");
  pillW = want;
  if (ui.open || closing) { shape(); return; }   // closePanel gives the window its size afterwards
  if (growing) invoke("set_expanded", pillSize()).catch(() => {}).then(() => { if (mine === widthToken) shape(); });
  else {
    shape();
    setTimeout(() => { if (mine === widthToken && !ui.open && !closing) invoke("set_expanded", pillSize()).catch(() => {}); }, 650);
  }
}

// ---------- AI quota and the glow (optional: the owner's own 9router) ----------
const AI_TAB = "@ai";
const AI_TINT = "#9e85ff";
const onAI = () => ui.tab === AI_TAB && nine.connected;
function leaveAI() { if (ui.tab === AI_TAB) ui.tab = (S.categories[0] || { key: "academic" }).key; }
// How much is left, as a colour: plenty, getting low, nearly gone (the same steps as the Mac)
const levelColor = (left) => left >= 50 ? "var(--green)" : left >= 20 ? "var(--orange)" : "var(--red)";
const aiColor = (provider) => ({ claude: "#cc8cf2", codex: "#73d9cc" }[provider] || AI_TINT);
// Two pictures in one place: the gauge, and the sparkles that breathe while an AI request runs. CSS
// shows one of them, so a request starting does not rebuild the pill.
const quotaIcon = (q) => `<span class="ic"><span class="still">${q.left < 20 ? ICON.warn : ICON.gauge}</span><span class="spark">${ICON.spark}</span></span>`;

// The glow around the shape while an AI request runs through 9router, in the provider's colour. It
// gives way when the pill has something to say about the session: paused, or the clock running out.
// It stays a moment after a request ends: an agent sends one after another, and it should not flicker.
const GLOW_HOLD = 1500, GLOW_FADE = 700;
let glowHeld = null, glowTimer = null, glowRoom = false, roomTimer = null;
function glowNow() {
  const t = run || rest;
  return nine.glowing && !(t && (t.paused || urgency() !== "calm")) ? nine.glowing : null;
}
function syncGlow() {
  const now = glowNow(), t = run || rest;
  if (now) { clearTimeout(glowTimer); glowTimer = null; glowHeld = now; }
  else if (t && (t.paused || urgency() !== "calm")) { clearTimeout(glowTimer); glowTimer = null; glowHeld = null; }   // the session's warning comes at once
  else if (glowHeld && !glowTimer) glowTimer = setTimeout(() => { glowTimer = null; if (!glowNow()) { glowHeld = null; syncGlow(); } }, GLOW_HOLD);
  const notch = $("#notch"), on = !!glowHeld;
  if (on) notch.style.setProperty("--ai", aiColor(glowHeld));
  if (on === notch.classList.contains("aiwork")) return;
  notch.classList.toggle("aiwork", on);
  // the window gets room below the pill before the glow comes in, and gives it back after it has gone
  clearTimeout(roomTimer);
  const room = () => { if (glowRoom === on) return; glowRoom = on; if (!ui.open && !closing) invoke("set_expanded", pillSize()).catch(() => {}); };
  if (on) room(); else roomTimer = setTimeout(room, GLOW_FADE);
}
// "in 2h 10m", "in 45m", "in 3d 4h"; nothing when unknown or already past
function resetText(at, now = Date.now()) {
  if (!at || at <= now) return "";
  const m = Math.ceil((at - now) / 60000), h = Math.floor(m / 60), d = Math.floor(h / 24);
  if (d) return `in ${d}d${h % 24 ? ` ${h % 24}h` : ""}`;
  if (h) return `in ${h}h${m % 60 ? ` ${m % 60}m` : ""}`;
  return `in ${m}m`;
}
function agoText(at) {
  const m = Math.floor((Date.now() - at) / 60000);
  return m < 1 ? "just now" : m < 60 ? `${m} min ago` : `${Math.floor(m / 60)} h ago`;
}
function aiTabHTML() {
  const tiles = nine.quotas.map((q) => q.windows.length ? q.windows.map((w) => {
    const full = w.unlimited || w.money != null, reset = resetText(w.resetAt);
    return `<div class="limit" title="${esc(q.label)}${q.plan ? " (" + esc(q.plan) + ")" : ""}: ${esc(w.leftText)}">
      <div class="split"><span class="name">${esc(q.label)}</span><span class="level" style="--t:${full ? "var(--green)" : levelColor(w.left)}">${!full && w.left < 20 ? ICON.warn : ""}${esc(w.leftText)}</span></div>
      <div class="sub">${esc(w.label)}${reset ? " · resets " + reset : ""}</div></div>`;
  }).join("") : `<div class="limit" title="${esc(q.note)}"><div class="split"><span class="name">${esc(q.label)}</span><span class="level" style="--t:var(--grey)">${ICON.warn}</span></div><div class="sub">${esc(q.note)}</div></div>`).join("");
  const empty = nine.problem ? "" : nine.updated ? "No AI accounts with limits in your 9router." : "Asking your 9router…";
  const accounts = nine.quotas.filter((q) => q.windows.length), pick = nine.showOnPill ? nine.pick || "lowest" : "off";
  const opt = (v, t) => `<option value="${esc(v)}" ${v === pick ? "selected" : ""}>${esc(t)}</option>`;
  const cost = [nine.costToday && `today ${nine.costToday}`, nine.costWeek && `7 days ${nine.costWeek}`].filter(Boolean).join(" · ");
  return `${nine.problem ? `<div class="split problem" role="alert"><span>${esc(nine.problem)}</span><button class="btn tiny" data-act="aiform">Connect again</button></div>` : ""}
    ${tiles ? `<div class="limits">${tiles}</div>` : empty ? `<div class="empty">${empty}</div>` : ""}
    <div class="split"><label class="check">On the pill <select id="aiPick">${opt("off", "Nothing")}${opt("lowest", "Lowest of all")}${accounts.map((q) => opt(q.id, q.label)).join("")}</select></label>
      <label class="check"><input type="checkbox" id="aiGlow" ${nine.glow ? "checked" : ""}> Glow while AI works</label></div>
    <div class="links"><span title="${cost ? "9router's own estimate, not a bill" : ""}">${cost ? "Est. cost " + esc(cost) : ""}</span>
      <button class="link" data-act="airefresh" title="${nine.updated ? "Updated " + agoText(nine.updated) : ""}" ${nine.busy ? "disabled" : ""}>${nine.busy ? "Refreshing…" : "Refresh"}</button><button class="link" data-act="aiopen" title="Open 9router in the browser">Dashboard ↗</button><button class="link" data-act="ask" data-what="nine" title="Forget the address and the password">Disconnect</button></div>`;
}
// The parts every form is made of: a title, rows with a name in front, a message, the buttons
const row = (label, inner) => `<div class="row"><label class="label">${label}</label>${inner}</div>`;
const field = (label, id, type, value, hint, max, extra = "") => `<div class="row"><label class="label" for="${id}">${label}</label><input type="${type}" id="${id}" maxlength="${max}" placeholder="${esc(hint)}" value="${esc(value)}" autocomplete="off" spellcheck="false"${extra}></div>`;
const problemHTML = (text) => text ? `<div class="problem" role="alert">${esc(text)}</div>` : "";
const btn = (act, text, cls = "", extra = "") => `<button class="btn ${cls}" data-act="${act}"${extra}>${text}</button>`;
const FILL = '<span class="fill"></span>';

function nineFormHTML() {
  const e = ui.nine, busy = e.busy ? " disabled" : "";
  return `<div class="form${e.offer ? " offer" : ""}">
    <h2>${e.offer ? "9router is running on this computer" : "Connect your 9router"}</h2>
    <p>See how much of each AI account's limit is left, from a 9router you run. The pill glows while an AI request runs. Optional.</p>
    ${field("Address", "aiAddr", "text", e.address, "", 200, busy)}
    ${field("Password", "aiPass", "password", e.password, "of the 9router dashboard (empty if it has none)", 200, busy)}
    <p>Both stay on this computer, the password in its credential store. A 9router on another computer needs https://.</p>
    ${problemHTML(e.problem)}
    <div class="actions">${FILL}${btn("cancel", e.offer ? "No thanks" : "Cancel")}${btn("aiconnect", e.busy ? "Connecting…" : "Connect", "primary", busy)}</div>
  </div>`;
}
function openNineForm(offer) {
  cancelEdit();
  ui.nine = { address: nine.address || nine.defaultAddress || "", password: "", problem: "", busy: false, offer: !!offer };
  if (!ui.open) openPanel(); else render();
  requestAnimationFrame(() => { const box = document.getElementById("aiPass"); if (box) { invoke("focus_window"); box.focus(); } });
}
async function connectNine() {
  const e = ui.nine;
  if (!e || e.busy) return;
  e.busy = true; e.problem = "";
  render();
  try {
    nine = await invoke("nine_connect", { address: e.address, password: e.password });
    if (ui.nine === e) { ui.nine = null; ui.tab = AI_TAB; }
  } catch (err) { e.problem = String(err); }
  e.busy = false; e.password = e.problem ? e.password : "";
  render();
}
function showAI() { ui.tab = AI_TAB; render(); invoke("nine_refresh", { force: false }).catch(() => {}); }
listen("ninerouter", (e) => {
  nine = e.payload;
  // a list being picked from, or a button being pressed, is not rebuilt under the mouse
  const picking = document.activeElement && document.activeElement.id === "aiPick";
  if (ui.open && (pressing || picking || !(onAI() || ui.tab === AI_TAB))) renderPill(); else render();
});
// Tray: Connect Your 9router… / AI Quota
listen("ninerouter-open", () => {
  if (!nine.connected) { openNineForm(); return; }
  cancelEdit();
  if (!ui.open) openPanel();
  showAI();
});

// The top of the open panel: what is running, with its buttons; a prayer that is near on a row of its own
const iconBtn = (act, svg, title) => `<button class="icon" data-act="${act}" title="${esc(title)}" aria-label="${esc(title)}">${svg}</button>`;
function statusHTML() {
  const t = run || rest, rem = reminder();
  const now = !t ? "" : `<div class="now">${activityOval()}<span class="fill sub">${t.paused ? "Paused" : run ? "" : "Stand up, drink water"}</span>${clockOval()}
    ${iconBtn("pause", t.paused ? ICON.play : ICON.pause, t.paused ? "Resume" : "Pause")}${run ? iconBtn("stop", ICON.stop, "Stop (saves the time so far)") : iconBtn("skip", ICON.skip, "Skip the break")}</div>`;
  const pray = !rem ? "" : `<div class="now">${oval(ic(MOON) + named(rem.name) + `<span>${esc(rem.label)}</span>`, GOLD, "", rem.phase === "soon" ? "Prayer time is near" : "It is time to pray")}${oval(prayerTime(rem), GOLD, "keep ink")}${FILL}
    ${rem.hit ? `${btn("praystart", "Start", "gold tiny", ` title="Start ${esc(rem.hit.s.name)} · ${esc(rem.hit.option)}"`)}${btn("praytick", "Already prayed", "tiny")}` : ""}${iconBtn("praydismiss", ICON.close, "Hide this reminder")}</div>`;
  return now + pray;
}

// Tabs: a picture each, the open one with its name. The categories scroll; +, People and AI stay put.
function tabHTML(key, label, color, icon, on, more = "", title = label, extra = "") {
  return `<span class="tab${on ? " on" : ""}" style="--c:${esc(color)}"><button data-act="tab" data-key="${esc(key)}" title="${esc(title)}" aria-label="${esc(label)}"${on ? ' aria-current="true"' : ""}>${ic(icon)}${on ? `<span>${esc(label)}</span>` : ""}${more}</button>${extra}</span>`;
}
function tabsHTML() {
  const tabs = S.categories.map((c) => {
    const on = c.key === ui.tab;
    const x = on && !c.builtIn ? `<button class="cross" data-act="ask" data-what="tab" title="Remove this tab" aria-label="Remove this tab">${ICON.close}</button>` : "";
    return tabHTML(c.key, c.label, c.color, catIcon(c.key), on, "", c.label, x);
  }).join("");
  const ppl = account.signedIn ? tabHTML(PEOPLE_TAB, "People", "#59a6ff", PERSON, onPeople(), "", "People: who is focusing now") : "";
  const low = nine.lowest != null ? `<span class="level" style="--t:${levelColor(nine.lowest)}">${Math.floor(nine.lowest)}%</span>` : "";
  const ai = nine.connected ? tabHTML(AI_TAB, "AI", AI_TINT, ICON.gauge, onAI(), low, "AI: how much of each account's limit is left") : "";
  return `<nav class="top" aria-label="Tabs"><div class="tabs">${tabs}</div><span class="space" data-drag></span>${iconBtn("addcat", ICON.plus, "Add a category")}${ppl}${ai}</nav>`;
}

function tileHTML(s) {
  const mins = S.todayMinutes[s.name] || 0, d = doneSet(), choices = s.options || [];
  const isRunning = run && run.name === s.name, done = s.isHabit && doneToday(s);
  // activities where every choice counts say how many are done, the rest their minutes
  const today = choices.length && s.needsAll ? `${choices.filter((o) => d.has(s.name + "|" + o)).length} of ${choices.length} today` : `${timeLabel(mins)} today`;
  const length = s.breakMinutes > 0 ? `${s.minutes} + ${s.breakMinutes} min` : `${s.minutes} min`;
  const state = isRunning ? `<span class="sub state">${run.paused ? ICON.pause + "Paused" : ICON.play + "Running"}</span>`
    : done ? `<span class="sub state">${ICON.check}${today}</span>` : `<span class="sub"><span class="brief">${s.minutes}m · </span>${today}</span>`;
  const title = `${s.name}: ${length}, ${timeLabel(mins)} today${done ? ", done" : ""}${choices.length ? ". Choices: " + choices.join(", ") : ""}`;
  const corner = (act, cls, svg, what) => `<button class="corner ${cls}" data-act="${act}" data-name="${esc(s.name)}" title="${what}" aria-label="${what}: ${esc(s.name)}">${svg}</button>`;
  return `<div class="tile${isRunning ? " running" : ""}${done ? " done" : ""}" style="--c:${accent(s.name)}">
    <button class="main" data-act="tap" data-name="${esc(s.name)}" title="${esc(title)}">${named(s.name)}<span class="sub length">${length}</span>${state}</button>
    ${s.isHabit ? corner("tick", "tick", ICON.check, "Already did it") : ""}${corner("edit", "edit", ICON.pencil, "Edit")}</div>`;
}
function gridHTML() {
  const list = S.subjects.filter((s) => s.category === ui.tab);
  return `<div class="grid">${list.map(tileHTML).join("")}<div class="tile add"><button class="main" data-act="add" title="Add an activity" aria-label="Add an activity">${ICON.plus}</button></div>
    ${list.length ? "" : `<span class="hint">Add your first ${esc(cat(ui.tab).label)} activity</span>`}</div>`;
}

// What is not needed at a glance, behind the three dots at the foot
function menuHTML() {
  const item = (act, svg, what, is = "") => `<button data-act="${act}">${svg}<span class="what">${what}</span><span class="is">${esc(is)}</span></button>`;
  const P = S.prayer && S.prayer.settings, A = S.autostart;
  return `<div class="menu" id="more">
    ${P ? item("pray", MOON, "Prayer times", P.enabled ? P.city : "Off") : ""}
    ${share.available ? item("share", ICON.share, "Share", ({ on: "On", stopping: "Stopping" })[share.state] || "Off") : ""}
    ${account.available ? item("people", PERSON, "People", account.signedIn ? account.username : "Log in") : ""}
    ${A && A.available ? item("startup", ICON.power, esc(A.label), A.enabled ? "On" : "Off") : ""}
    ${item("checkupdate", ICON.update, checking ? "Checking…" : "Check for updates", "v" + (S.version || "?"))}
    ${item("askquit", ICON.close, "Quit KaizeNotch")}</div>`;
}
// The foot: today's total and the next prayer, or what was just said; then what is on, and the report
function footHTML() {
  const next = reminder() ? null : nextPrayer(), said = ui.flash ? `<span class="say fill" role="status" title="${esc(ui.flash)}">${esc(ui.flash)}</span>` : ui.problem ? `<span class="problem fill" role="alert">${esc(ui.problem)}</span>` : "";
  const link = (act, inner, title, extra = "") => `<button class="link" data-act="${act}" title="${esc(title)}"${extra}>${inner}</button>`;
  return `<div class="foot">${said || `<span class="total">${timeLabel(todayTotal())} today</span>${next ? link("pray", `${MOON}${esc(next.name)} ${esc(next.label)}`, "Prayer times") : ""}${FILL}`}
    ${update ? btn("update", "Update ↗", "primary tiny", ` title="v${esc(update)} is out: open the download page. With Scoop: quit KaizeNotch, then scoop update; scoop update kaizenotch"`) : ""}
    ${share.state === "on" ? link("share", '<span class="live"></span>Sharing', "My report is shared on the web") : share.state === "stopping" ? link("share", "Still online", "Sharing is being stopped, but the page may still be online") : ""}
    ${link("report", ICON.chart + "Report", "Open my report")}${link("more", ICON.more, "More", ` aria-label="More" aria-expanded="${ui.menu}"`)}</div>`;
}

// Before anything is removed: what goes, what stays, and a way back
const QUESTIONS = {
  subject: () => [`Delete ${ui.editing}?`, "Past sessions stay in your history.", "delete", "Delete", "Keep"],
  tab: () => [`Delete ${cat(ui.tab).label}?`, "Only a tab without activities can go. Past sessions stay in your history.", "rmcat", "Delete", "Keep"],
  share: () => ["Stop sharing?", "The copy on the web is deleted and the link stops working.", "sharestop", "Stop sharing", "Keep"],
  nine: () => ["Disconnect 9router?", "KaizeNotch forgets its address and password.", "aioff", "Disconnect", "Keep"],
  voice: () => ["Delete your voice?", "It is removed from the service.", "voicedrop", "Delete", "Keep"],
};
function questionHTML() {
  const [title, text, act, yes, no] = QUESTIONS[ui.asking]();
  return `<div class="form"><h2>${esc(title)}</h2><p>${text}</p>${problemHTML(ui.askProblem)}
    <div class="actions">${btn(act, yes, "danger")}${FILL}${btn("keep", no)}</div></div>`;
}

function shareHTML() {
  if (share.state === "working") return `<div class="form"><h2>Share</h2><p role="status">Working…</p></div>`;
  if (share.state === "on") {
    return `<div class="form"><h2>Your report is on the web</h2>
      ${row("Your link", `<input type="text" id="shareUrl" readonly aria-label="Your link" value="${esc(share.url)}">`)}
      <p>${share.updated ? "Updated " + esc(share.updated) : "First upload is on its way"} · anyone with the link can see what is switched on below</p>
      <label class="check"><input type="checkbox" id="shareLive" ${share.live !== false ? "checked" : ""}> <span><b>Live:</b> show what I am doing right now on the page</span></label>
      <label class="check"><input type="checkbox" id="shareSessions" ${share.sessions !== false ? "checked" : ""}> <span><b>Sessions:</b> show my list of sessions (with start and end times)</span></label>
      ${problemHTML(share.error)}
      <div class="actions">${btn("ask", "Stop sharing", "remove", ' data-what="share"')}${FILL}${btn("cancel", "Close")}${btn("shareopen", "Open")}${btn("sharecopy", "Copy link", "primary")}</div></div>`;
  }
  if (share.state === "stopping") {
    return `<div class="form"><h2>Stopping</h2>
      <p>Nothing is sent any more, but the page may still be online.</p>${problemHTML(share.error)}
      <div class="actions">${FILL}${btn("cancel", "Close")}${btn("sharestop", "Try again now", "primary")}</div></div>`;
  }
  return `<div class="form"><h2>Share</h2>
    <p>Put a read-only copy of your report on the web and get a link for your phone or a friend.</p>
    <p>Your habits, streaks, totals and list of sessions are uploaded. You can switch the session list and the live status off afterwards. No account needed. You can stop any time.</p>
    ${problemHTML(share.error)}
    <div class="actions">${FILL}${btn("cancel", "Cancel")}${btn("sharestart", "Create my link", "primary")}</div></div>`;
}

// Prayer times: on or off, the place, the method
function prayerFormHTML() {
  const e = ui.pray, P = S.prayer;
  const cities = P.cities.map((c) => `<option value="${esc(c.name)}" ${!e.custom && c.name === e.city ? "selected" : ""}>${esc(c.name)}</option>`).join("")
    + `<option value="__custom" ${e.custom ? "selected" : ""}>Somewhere else (type the coordinates)</option>`;
  const methods = P.methods.map((m) => `<option value="${esc(m.key)}" ${m.key === e.method ? "selected" : ""}>${esc(m.label)}</option>`).join("");
  const today = P.times.filter((t) => t.day === 0).map((t) => `${esc(t.name)} <b>${esc(t.label)}</b>`).join(" · ");
  const place = (id, hint, value, extra) => `<input type="text" id="${id}" placeholder="${hint}" aria-label="${hint}" value="${esc(value)}" ${extra}>`;
  return `<div class="form"><h2>Prayer times</h2>
    <label class="check"><input type="checkbox" id="prayOn" ${e.enabled ? "checked" : ""}> Show a countdown ${P.remindMinutes} minutes before each prayer</label>
    <div class="row"><label class="label" for="prayCity">Place</label><select id="prayCity">${cities}</select></div>
    ${e.custom ? `<div class="row"><span class="label"></span>${place("prayName", "Name", e.city, 'maxlength="40"')}${place("prayLat", "Latitude", e.lat, 'inputmode="decimal"')}${place("prayLon", "Longitude", e.lon, 'inputmode="decimal"')}</div>` : ""}
    <div class="row"><label class="label" for="prayMethod">Method</label><select id="prayMethod">${methods}</select></div>
    <label class="check"><input type="checkbox" id="prayHanafi" ${e.hanafi ? "checked" : ""}> Hanafi (the later Asar)</label>
    ${today ? `<div class="praytimes">${today}</div>` : ""}
    <p>Worked out on this computer from the place; nothing is sent. A mosque's timetable can differ by a few minutes.</p>
    ${problemHTML(ui.prayProblem)}
    <div class="actions">${FILL}${btn("cancel", "Cancel")}${btn("praysave", "Save", "primary")}</div></div>`;
}

async function savePrayer() {
  const e = ui.pray, lat = Number(e.lat), lon = Number(e.lon);
  if (String(e.lat).trim() === "" || String(e.lon).trim() === "" || !isFinite(lat) || !isFinite(lon)) {
    ui.prayProblem = "Type the latitude and longitude as numbers, like 3.139 and 101.687";
    return render();
  }
  try {
    S = await invoke("save_prayer", { settings: { enabled: !!e.enabled, city: e.city, lat, lon, method: e.method, hanafi: !!e.hanafi } });
    ui.praying = false;
    ui.prayProblem = "";
    prayDismissed = "";
  } catch (err) {
    ui.prayProblem = String(err);
  }
  render();
}

// Start with Windows: the switch
function startupFormHTML() {
  const A = S.autostart;
  return `<div class="form"><h2>Startup</h2>
    <label class="check"><input type="checkbox" id="autoOn" ${A.enabled ? "checked" : ""}> ${esc(A.label)}</label>
    <p>KaizeNotch opens by itself, quietly, when you sign in. Nothing is sent anywhere. It is only for you: other people on this computer are not affected.</p>
    ${problemHTML(ui.startupProblem)}
    <div class="actions">${FILL}${btn("cancel", "Close")}</div></div>`;
}

// The one-time question, shown above the tiles until it is answered (never switched on without a Yes)
function startupOfferHTML() {
  return `<div class="form offer"><h2>Open KaizeNotch when ${esc(S.autostart.when)}?</h2>
    <p>You can change this any time in the menu behind the three dots.</p>
    ${problemHTML(ui.startupProblem)}
    <div class="actions">${FILL}${btn("autolater", "Not now")}${btn("autoyes", "Yes", "primary")}</div></div>`;
}

async function setStartup(on) {
  try {
    S = await invoke("set_autostart", { on });
    ui.startupProblem = "";
  } catch (err) {
    ui.startupProblem = String(err);
    try { S = await invoke("get_state"); } catch (_) { /* keep what is shown */ }
  }
  render();
}

// ---------- account and People (optional) ----------
// A nudge is one of these, by number. To someone who allows it ("custom" on their row), also the
// sender's own words (one line of NUDGE_TEXT_MAX) and own sound.
const NUDGES = ["Study, study!", "Focus with me?", "You can do it!", "Take a break"];
// ...and comes with one of these sounds, also by number (the same order as NUDGE_SOUND_NAMES in
// account.rs). The sender picks; the choice is remembered on this computer.
const NUDGE_SOUNDS = ["Default", "Ding", "Chimes", "Notify", "Tada", "Chord"];
const NOTE = '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 2.5v8.1A2.4 2.4 0 1 0 7.5 13V5.6l5-1.2v4.7A2.4 2.4 0 1 0 14 11.5V1z" fill="currentColor"/></svg>';
const NUDGE_TEXT_MAX = 60;
const writingNudge = () => document.activeElement && document.activeElement.id === "nudgeText" && document.hasFocus();
// "My voice": chosen instead of one of the sounds above. A copy stays here, to play before sending.
const myVoice = () => localStorage.getItem("myVoice") || "";
const useVoice = (p) => !!(p && p.custom && account.voice && localStorage.getItem("nudgeVoice") === "1");
const forgetVoice = () => { localStorage.removeItem("myVoice"); localStorage.removeItem("nudgeVoice"); };
let playing = null;
function playWav(wav) {
  if (typeof wav !== "string" || !/^UklGR[A-Za-z0-9+/=]+$/.test(wav)) return Promise.reject(new Error("not a sound"));
  if (playing) playing.pause();
  playing = new Audio("data:audio/wav;base64," + wav);
  return playing.play();
}
// Any sound file the web view can read becomes the one kind the service takes: the first 5 seconds,
// mono, 16 kHz, as loud as a normal sound at most. Returns it as base64 WAV.
const VOICE_RATE = 16000, VOICE_SECONDS = 5;
async function toVoice(file) {
  if (file.size > 30 * 1024 * 1024) throw "That file is too big. Pick one under 30 MB.";
  const bad = "That file could not be read as a sound. Try an MP3 or WAV.";
  const ctx = new AudioContext();
  let buf;
  try { buf = await ctx.decodeAudioData(await file.arrayBuffer()); } catch (_) { throw bad; } finally { ctx.close(); }
  const length = Math.floor(Math.min(VOICE_SECONDS, buf.duration) * VOICE_RATE);
  if (length < VOICE_RATE / 10) throw "That sound is too short.";
  const off = new OfflineAudioContext(1, length, VOICE_RATE), src = off.createBufferSource();
  src.buffer = buf; src.connect(off.destination); src.start();
  const d = (await off.startRendering()).getChannelData(0);
  let peak = 0;
  for (const x of d) peak = Math.max(peak, Math.abs(x));
  if (peak < 0.001) throw "That sound is silent.";
  const gain = Math.min(0.8 / peak, 4), fade = VOICE_RATE * 0.04;
  const bytes = new Uint8Array(44 + length * 2), v = new DataView(bytes.buffer);
  const word = (at, t) => { for (let i = 0; i < 4; i++) bytes[at + i] = t.charCodeAt(i); };
  word(0, "RIFF"); v.setUint32(4, 36 + length * 2, true); word(8, "WAVE"); word(12, "fmt "); v.setUint32(16, 16, true);
  v.setUint16(20, 1, true); v.setUint16(22, 1, true); v.setUint32(24, VOICE_RATE, true); v.setUint32(28, VOICE_RATE * 2, true);
  v.setUint16(32, 2, true); v.setUint16(34, 16, true); word(36, "data"); v.setUint32(40, length * 2, true);
  for (let i = 0; i < length; i++) v.setInt16(44 + i * 2, Math.max(-1, Math.min(1, d[i] * gain * Math.min(1, (length - i) / fade))) * 32767, true);
  let text = "";
  for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return btoa(text);
}
async function saveVoice(wav) {
  await acct(async () => {
    account = await invoke("account_voice", { wav });
    localStorage.setItem("myVoice", wav); localStorage.setItem("nudgeVoice", "1");
    playWav(wav).catch(() => {});
    flash("Your voice is saved. It plays with your nudges.", 3);
  });
}
// The system's file window. The field lives outside the panel, so a redraw does not lose it; and the
// panel stays open while the window is up (the mouse leaves the notch).
const voiceFile = document.createElement("input");
voiceFile.type = "file"; voiceFile.accept = "audio/*"; voiceFile.hidden = true; voiceFile.id = "voiceFile";
document.body.appendChild(voiceFile);
voiceFile.addEventListener("cancel", () => { ui.picking = false; render(); });
voiceFile.addEventListener("change", async () => {
  ui.picking = false;
  const f = voiceFile.files[0];
  voiceFile.value = "";                  // the same file can be picked again
  if (!f) return render();
  ui.acct.problem = "";
  try { await saveVoice(await toVoice(f)); } catch (err) { ui.acct.problem = String(err); render(); }
});
// not every web view says "cancel": coming back to the page without a file ends it too
window.addEventListener("focus", () => { if (ui.picking) setTimeout(() => { if (ui.picking && !voiceFile.files.length) { ui.picking = false; render(); } }, 1500); });
function nudgeSound() {
  const n = Number(localStorage.getItem("nudgeSound"));
  return Number.isInteger(n) && n >= 0 && n < NUDGE_SOUNDS.length ? n : 0;
}
function pickNudgeSound(n) {
  if (!(n >= 0 && n < NUDGE_SOUNDS.length)) return;
  localStorage.setItem("nudgeSound", String(n));
  localStorage.removeItem("nudgeVoice");
  invoke("nudge_sound_try", { sound: n }).catch(() => {});   // hear it before sending it
  render();
}
let nudge = null;        // the nudge the pill is showing: { from, kind, at, until }
let pressing = false;    // a mouse button is down: do not rebuild what is under it, or the click is lost
document.addEventListener("mousedown", () => { pressing = true; }, true);
document.addEventListener("mouseup", () => { setTimeout(() => { pressing = false; }, 0); }, true);
listen("nudge", (e) => {
  const p = e.payload || {};
  if (typeof p.from !== "string") return;
  const text = typeof p.text === "string" ? p.text.slice(0, NUDGE_TEXT_MAX) : "", long = text ? 20000 : 12000;
  nudge = { from: p.from, kind: p.kind | 0, text, at: Date.now(), until: Date.now() + long };
  // own words or sound: kept at the top of the panel until closed, to read in full and hear again
  if (text || p.wav) ui.got = { from: p.from, text: text || NUDGES[p.kind | 0] || "", wav: p.wav || "" };
  if (p.wav) playWav(p.wav).catch(() => invoke("nudge_sound_try", { sound: 0 }).catch(() => {}));
  render();
  const notch = $("#notch");                    // and the pill waves, so it is noticed
  notch.classList.remove("pop"); void notch.offsetWidth; notch.classList.add("pop");
  setTimeout(() => notch.classList.remove("pop"), 750);
  setTimeout(() => { if (nudge && Date.now() >= nudge.until) { nudge = null; render(); } }, long + 100);
});
async function sendNudge(to, kind, text) {
  const voice = useVoice((people || []).find((p) => p.username === to));
  ui.nudgeTo = null; ui.acct.problem = "";
  try {
    await invoke("people_nudge", { to, kind, sound: nudgeSound(), text: text || "", voice });
    ui.nudgeText = "";
    flash("Sent to " + to + ": " + (text || NUDGES[kind]), 3);
  } catch (err) { ui.acct.problem = String(err); render(); }
}
async function sendOwn(to) {
  const text = (ui.nudgeText || "").trim();
  if (text) await sendNudge(to, 0, text);
}
// Logged in, People is a tab of its own beside the categories ("@" cannot be in a category's key)
const PEOPLE_TAB = "@people";
const onPeople = () => ui.tab === PEOPLE_TAB && account.signedIn;
function leavePeople() { if (ui.tab === PEOPLE_TAB) ui.tab = (S.categories[0] || { key: "academic" }).key; }
// Who sees me, like a messaging app's "last seen": nobody, the people I select, or anyone
const AUDIENCE = {
  private: ["Private", "Nobody sees you. You still see the people who are shown to you."],
  selected: ["Selected", "Only the people you select see your username, the category and the time left."],
  anyone: ["Anyone", "Everyone sees your username, the category and the time left, also on the web page."],
};
const ALLOW_MAX = 50;
// The names selected: while "Selected" is being set up they are in ui.allow (nothing is sent before
// the first name: "selected" with nobody would be the same as private)
function allowNow() { return ui.allow || account.allow || []; }
function audienceHTML(busy) {
  const now = ui.audPick || account.audience || "private", names = allowNow();
  const seg = Object.keys(AUDIENCE).map((k) => `<button role="radio" aria-checked="${k === now}" class="${k === now ? "on" : ""}" data-act="aud" data-aud="${k}"${busy}>${AUDIENCE[k][0]}</button>`).join("");
  const picker = now !== "selected" ? "" : `<div class="pallow">
      ${names.map((n) => `<span class="pchip">${esc(n)}<button data-act="audremove" data-name="${esc(n)}" title="Remove ${esc(n)}" aria-label="Remove ${esc(n)}"${busy}>${ICON.close}</button></span>`).join("")}
      <input id="audAdd" type="text" aria-label="Add a username" placeholder="${names.length ? "Add a username" : "Type a username, then Enter"}" value="${esc(ui.audAdd || "")}" maxlength="20" spellcheck="false" autocomplete="off"${busy}>${btn("audadd", "Add", "tiny", busy)}</div>`;
  const count = now === "selected" ? (names.length ? ` ${names.length} selected.` : " Nobody is selected yet, so nobody sees you.") : "";
  return `<div class="card">
    <div class="split"><b>Who sees me</b><div class="seg" role="radiogroup" aria-label="Who sees me">${seg}</div></div>
    <p>${AUDIENCE[now][1]}${count}</p>${picker}
    ${now !== "private" ? `<label class="check" title="Off: only the category is shown"><input type="checkbox" id="showDetail" ${account.detail ? "checked" : ""}${busy}> <span>Also show the activity's name, like <b>Personal · Eat</b></span></label>
    <label class="check" title="Off: you only get the fixed messages and sounds"><input type="checkbox" id="allowCustom" ${account.custom ? "checked" : ""}${busy}> Let people send me their own messages and voices</label>` : ""}</div>`;
}
async function setAudience(audience, allow) {
  await acct(async () => {
    try { account = await invoke("account_audience", { audience, allow }); ui.allow = null; ui.audPick = null; }
    catch (err) { account = await invoke("account_info"); throw err; }
    lastNow = "";              // shown in the middle of a session: say it at once
  });
  loadPeople();
}
async function pickAudience(k) {
  ui.acct.problem = "";
  if (k === "selected" && !allowNow().length) {   // choose the names first; private until then
    ui.audPick = "selected"; ui.allow = [];
    if (account.audience !== "private") await setAudience("private", []);
    ui.audPick = "selected"; ui.allow = [];
    render();
    const box = document.getElementById("audAdd"); if (box) box.focus();
    return;
  }
  await setAudience(k, allowNow());
}
async function addAllowed() {
  const name = (ui.audAdd || "").trim().replace(/^@/, ""), names = allowNow();
  if (!name) return;
  const problem = !/^[A-Za-z0-9_]{3,20}$/.test(name) ? "Usernames are 3 to 20 letters, digits or _."
    : name.toLowerCase() === String(account.username).toLowerCase() ? "That is you."
    : names.some((n) => n.toLowerCase() === name.toLowerCase()) ? name + " is already selected."
    : names.length >= ALLOW_MAX ? "You can select up to " + ALLOW_MAX + " people." : "";
  if (problem) { ui.acct.problem = problem; render(); return; }
  ui.audAdd = "";
  await setAudience("selected", [...names, name]);
  const box = document.getElementById("audAdd"); if (box) box.focus();
}
async function removeAllowed(name) {
  const names = allowNow().filter((n) => n !== name);
  if (names.length) await setAudience("selected", names);
  else { await setAudience("private", []); ui.audPick = "selected"; ui.allow = []; render(); }   // nobody left: nobody sees you
}

// The sounds a nudge to this person can arrive with: the fixed ones, and one's own if they allow it
function soundsHTML(p) {
  const own = useVoice(p), chip = (on, act, extra, t) => `<button role="radio" aria-checked="${on}" class="btn tiny${on ? " on" : ""}" data-act="${act}" ${extra}>${t}</button>`;
  const sounds = NUDGE_SOUNDS.map((t, i) => chip(!own && i === nudgeSound(), "nudgesound", `data-sound="${i}" title="Play ${t} and send nudges with it"`, t)).join("");
  const mine = !p.custom ? "" : !account.voice ? btn("voicepick", "Upload voice…", "tiny", ' title="Pick a sound file (MP3, WAV, M4A...). The first 5 seconds are used."')
    : chip(own, "voiceuse", 'title="Play it and send nudges with it"', "My voice") + btn("voicepick", "Replace…", "tiny", ' title="Pick another sound file"') + btn("ask", "Delete voice", "tiny remove", ' data-what="voice"');
  return `<div class="line" role="radiogroup" aria-label="The sound it arrives with"><span class="label" title="The sound it arrives with">${NOTE}Sound</span>${sounds}${mine}</div>`;
}
function gotHTML() {
  const g = ui.got;
  return g ? `<div class="got">${ic(ICON.bell)}<span class="words"><b>${esc(g.from)}</b> ${esc(g.text)}</span>${g.wav ? btn("gotplay", "Play", "tiny") : ""}${iconBtn("gotclose", ICON.close, "Close")}</div>` : "";
}

// What the People tab shows in place of the activities
function peopleTabHTML() {
  const busy = ui.acct.busy ? " disabled" : "";
  return `<div id="peopleBox">${peopleRowsHTML()}</div>
    ${problemHTML(ui.acct.problem)}
    ${audienceHTML(busy)}
    <div class="links"><span>Logged in as <b>${esc(account.username)}</b></span><button class="link" data-act="peopleweb" title="Open the People page in the browser">Web page ↗</button><button class="link" data-act="people" title="Log out or delete the account">Account</button></div>`;
}
const PERSON = '<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="6" cy="5" r="2.4" fill="currentColor"/><path d="M1.5 13c0-2.5 2-4 4.5-4s4.5 1.5 4.5 4z" fill="currentColor"/><circle cx="11.6" cy="5.6" r="1.8" fill="currentColor" opacity=".6"/><path d="M11.4 8.6c1.9 0 3.3 1.2 3.3 3.2h-2.6c-.1-1.2-.6-2.3-1.5-3.1.3-.1.5-.1.8-.1z" fill="currentColor" opacity=".6"/></svg>';

// What someone is doing this second, from what their app last said. A status that was never ended
// (the app was closed) runs out by itself.
function personNow(p) {
  const age = Date.now() / 1000 + peopleSkew - (p.updatedAt || 0), rem = p.remaining || 0;
  if (p.state === "running" || p.state === "break") {
    const left = rem - age;
    return left > -90 ? { state: p.state, left: Math.max(0, left) } : { state: "idle" };
  }
  if (p.state === "paused") return age < 2 * 3600 ? { state: "paused", left: rem } : { state: "idle" };
  return { state: "idle" };
}
function peopleRowsHTML() {
  if (!people) return `<div class="empty">${peopleProblem ? esc(peopleProblem) : "Loading…"}</div>`;
  if (!people.length) return `<div class="empty">Nobody is shown to you yet.</div>`;
  const rank = { running: 0, break: 1, paused: 2, idle: 3 };
  const rows = people.map((p) => ({ p, st: personNow(p) }))
    .sort((a, b) => rank[a.st.state] - rank[b.st.state] || String(a.p.username).localeCompare(String(b.p.username)));
  const focusing = rows.filter((r) => r.st.state === "running").length;
  const head = `<div class="phead"><b>${focusing}</b> focusing now · ${rows.length} shown</div>`;
  return head + `<div class="plist">` + rows.map(({ p, st }) => {
    const c = st.state !== "idle" && /^#[0-9a-fA-F]{6}$/.test(p.color || "") ? p.color : "";
    // "Personal · Eat": the activity's name is there only if its owner chose to show it
    const doing = (p.category ? " · " + esc(p.category) : "") + (typeof p.activity === "string" && p.activity ? " · " + esc(p.activity.slice(0, 40)) : "");
    const what = st.state === "running" ? "Focusing" + doing : st.state === "break" ? "On a break"
      : st.state === "paused" ? "Paused" + doing : "Not focusing";
    const me = account.username && String(p.username).toLowerCase() === account.username.toLowerCase();
    const pick = !me && ui.nudgeTo === p.username;
    const can = !me && /^[A-Za-z0-9_]{3,20}$/.test(p.username);
    const inner = `<span class="face"${c ? ` style="--c:${c}"` : ""}>${esc(String(p.username || "?").slice(0, 1).toUpperCase())}</span><span class="who">${esc(p.username)}</span><span class="doing">${me ? "You · " : ""}${what}</span>${st.state !== "idle" ? `<span class="left">${clock(st.left)}</span>` : ""}`;
    return (can ? `<button class="prow can${pick ? " picked" : ""}" data-act="nudgepick" data-name="${esc(p.username)}" aria-expanded="${pick}" title="Send ${esc(p.username)} a nudge">${inner}</button>` : `<div class="prow">${inner}</div>`)
      + (pick ? `<div class="pnudge">${NUDGES.map((t, i) => btn("nudge", esc(t), "tiny on", ` data-name="${esc(p.username)}" data-kind="${i}"`)).join("")}
        ${p.custom ? `<div class="line"><input id="nudgeText" type="text" aria-label="Your own message" maxlength="${NUDGE_TEXT_MAX}" placeholder="Or type your own message" value="${esc(ui.nudgeText || "")}" spellcheck="false" autocomplete="off">${btn("nudgetext", "Send", "", ` data-name="${esc(p.username)}"`)}</div>` : ""}
        ${soundsHTML(p)}${p.custom ? "" : `<span class="line">${esc(p.username)} takes only these messages and sounds.</span>`}</div>` : "");
  }).join("") + `</div>`;
}
async function loadPeople() {
  if (!onPeople() || !ui.open) return;
  try {
    const d = await invoke("people_list");
    people = Array.isArray(d && d.people) ? d.people.filter((p) => p && typeof p.username === "string") : [];
    if (d && typeof d.now === "number") { const k = d.now - Date.now() / 1000; if (Math.abs(k - peopleSkew) > 8) peopleSkew = k; }
    peopleProblem = "";
  } catch (err) { if (!people) peopleProblem = String(err); }
  if (onPeople() && !pressing && !writingNudge()) render();
}
setInterval(loadPeople, 6000);
// the countdowns move every second without redrawing the form
setInterval(() => { const box = onPeople() && !pressing && document.getElementById("peopleBox"); if (box && !writingNudge()) redraw(box, peopleRowsHTML()); }, 1000);

// My sessions on my other devices: the switch, what it does, and how it went
function syncHTML(busy) {
  const ago = Math.round((Date.now() - sync.last) / 60000);
  const how = sync.problem ? sync.problem : sync.busy ? "Syncing…" : !sync.last ? "" : ago < 1 ? "Synced just now." : ago < 60 ? `Synced ${ago} min ago.` : "Synced " + new Date(sync.last).toLocaleString([], { weekday: "short", hour: "2-digit", minute: "2-digit" }) + ".";
  return `<label class="check"><input type="checkbox" id="syncOn" ${sync.on ? "checked" : ""}${busy}> Sync my sessions with my other devices</label>
    ${ui.syncOff ? `<div class="actions"><span class="fill">Off here. Delete the copy online too? (A device that still syncs puts it back.)</span>${btn("synckeep", "Keep it", "", busy)}${btn("syncforget", "Delete it", "remove", busy)}</div>`
      : `<p>${sync.on ? "Each device needs this switched on." : "Finished sessions (activity, category and times) are kept with your account, for you only."} ${esc(how)}${sync.on && sync.refused ? ` ${sync.refused} could not be synced.` : ""}</p>`}`;
}
async function setSync(on, forget) {
  ui.syncOff = false;
  await acct(async () => { try { sync = await invoke("sync_set", { on, forget }); } catch (err) { sync = await invoke("sync_info"); throw err; } });
  if (!on && !forget && !ui.acct.problem) { ui.syncOff = true; render(); }
}

function peopleFormHTML() {
  const a = ui.acct, busy = a.busy ? " disabled" : "", working = (text) => a.busy ? "Working…" : text;
  const problem = a.problem ? problemHTML(a.problem) : a.note ? `<div class="note" role="status">${esc(a.note)}</div>` : "";
  const mode = (to, text) => btn("acmode", text, "", ` data-mode="${to}"`);
  const form = (title, text, fields, actions) => `<div class="form"><h2>${title}</h2>${text ? `<p>${text}</p>` : ""}${fields}${problem}<div class="actions">${actions}</div></div>`;
  if (account.signedIn) {
    const name = a.newName == null ? account.username : a.newName, same = name.trim() === account.username;
    return form(`Logged in as ${esc(account.username)}`, "",
      `<div class="row"><label class="label" for="acNew">Username</label><input type="text" id="acNew" maxlength="20" placeholder="3 to 20 letters, digits or _" value="${esc(name)}" autocomplete="off" spellcheck="false"${busy}>${btn("acrename", "Change", "", busy || (same ? " disabled" : ""))}</div>
      <p>A new username is what other people see. You still log in with your email or your first username.</p>
      ${syncHTML(busy)}
      <p>Logging out takes you off the People list and makes this computer forget the account. You can log in again any time.</p>`,
      a.sure ? `${btn("acdelete", "Delete account", "danger", busy)}<b class="fill">Delete your account for good?</b>${btn("acnotsure", "Keep it")}`
        : `${btn("acsure", "Delete…", "remove", ' title="Delete this account"')}${FILL}${btn("cancel", "Close")}${btn("aclogout", a.stuck ? "Log out anyway" : "Log out", "", busy)}`);
  }
  if (a.mode === "signup") {
    return form("Sign up", "An account is optional. It lets you see who is focusing now, and be seen if you choose to.",
      field("Username", "acName", "text", a.name, "3 to 20 letters, digits or _", 20) + field("Email", "acEmail", "email", a.email, "for the code and a forgotten password", 254) + field("Password", "acPass", "password", a.password, "8 or more, with a letter and a digit", 128),
      FILL + mode("login", "Back") + btn("accreate", working("Create account"), "primary", busy));
  }
  if (a.mode === "code") {
    return form("Confirm your email", "We sent a code to your email. Type it here to finish.", field("Code", "acCode", "text", a.code, "6 digits", 10),
      btn("acresend", "Send again", "", busy) + FILL + mode("login", "Back") + btn("acconfirm", working("Confirm"), "primary", busy));
  }
  if (a.mode === "reset") {
    return form("New password", "If that account exists, a code is on its way to its email. Type it with a new password.",
      field("Code", "acCode", "text", a.code, "6 digits", 10) + field("Password", "acPass", "password", a.password, "8 or more, with a letter and a digit", 128),
      FILL + mode("login", "Back") + btn("acreset", working("Save password"), "primary", busy));
  }
  return form("People", "Log in to see who is focusing right now. Optional: KaizeNotch works the same without an account.",
    field("Username", "acName", "text", a.name, "or your email", 254) + field("Password", "acPass", "password", a.password, "", 128),
    `<button class="link" data-act="acforgot"${busy}>Forgot password</button>${FILL}${btn("cancel", "Close")}${mode("signup", "Sign up")}${btn("aclogin", working("Log in"), "primary", busy)}`);
}

// One account action: the button says Working…, a problem is shown in the form
async function acct(work) {
  const a = ui.acct;
  if (a.busy) return;
  a.busy = true; a.problem = ""; a.note = "";
  render();
  try { await work(a); } catch (err) { a.problem = String(err); }
  a.busy = false;
  render();
}
const acctActions = {
  aclogin: () => acct(async (a) => {
    const r = await invoke("account_log_in", { name: a.name, password: a.password });
    if (r && r.needsCode) { a.mode = "code"; a.code = ""; a.note = "Your email is not confirmed yet. Type the code we sent, or press Send again."; return; }
    account = r; a.password = ""; a.mode = "login"; people = null;
    ui.people = false; ui.tab = PEOPLE_TAB;
    loadPeople();
  }),
  accreate: () => acct(async (a) => {
    await invoke("account_sign_up", { username: a.name, email: a.email, password: a.password });
    a.mode = "code"; a.code = "";
  }),
  acconfirm: () => acct(async (a) => {
    await invoke("account_confirm", { username: a.name, code: a.code });
    a.code = "";
    if (!a.password) { a.mode = "login"; a.note = "Email confirmed. Log in now."; return; }
    const r = await invoke("account_log_in", { name: a.name, password: a.password });   // straight in after signing up
    if (r && !r.needsCode) { account = r; a.password = ""; a.mode = "login"; people = null; ui.people = false; ui.tab = PEOPLE_TAB; loadPeople(); }
  }),
  acresend: () => acct(async (a) => { await invoke("account_resend", { username: a.name }); a.note = "A new code is on its way."; }),
  acforgot: () => acct(async (a) => { await invoke("account_forgot", { name: a.name }); a.mode = "reset"; a.code = ""; a.password = ""; }),
  acreset: () => acct(async (a) => {
    await invoke("account_reset", { name: a.name, code: a.code, password: a.password });
    a.mode = "login"; a.code = ""; a.password = ""; a.note = "Password changed. Log in with the new one.";
  }),
  acrename: () => acct(async (a) => {
    const name = (a.newName || "").trim().replace(/^@/, "");
    if (!/^[A-Za-z0-9_]{3,20}$/.test(name)) throw "Usernames are 3 to 20 letters, digits or _.";
    account = await invoke("account_rename", { username: name });
    a.newName = null; people = null; lastNow = "";
    a.note = "Your username is now " + account.username + ".";
    loadPeople();
  }),
  aclogout: () => acct(async (a) => {
    try { account = await invoke("account_log_out", { anyway: a.stuck }); } catch (err) { a.stuck = true; throw err; }
    a.stuck = false; forgetVoice(); ui.got = null; people = null; ui.allow = null; ui.audPick = null; ui.audAdd = ""; a.sure = false; leavePeople();
  }),
  acdelete: () => acct(async (a) => { account = await invoke("account_delete"); forgetVoice(); ui.got = null; people = null; a.sure = false; a.name = ""; leavePeople(); a.note = "Your account was deleted."; }),
};
// The form that is open, by name; "" when none is
const formOpen = () => ui.asking ? "ask:" + ui.asking : ui.startup ? "startup" : ui.people ? "people:" + (account.signedIn ? "in" : ui.acct.mode) : ui.nine ? "nine" : ui.praying ? "pray"
  : ui.quitting ? "quit" : ui.sharing ? "share" : ui.addingCat ? "cat" : ui.adding ? "add" : ui.editing !== null ? "edit" : ui.choosing ? "choose" : S.autostart && S.autostart.ask ? "offer" : "";
const FORMS = {
  startup: startupFormHTML, people: peopleFormHTML, nine: nineFormHTML, pray: prayerFormHTML, share: shareHTML, offer: startupOfferHTML, ask: questionHTML,
  quit: () => `<div class="form"><h2>Quit KaizeNotch?</h2><p>KaizeNotch closes and the pill disappears until you open it again.${run ? " The running session is saved first." : ""}</p>
    <div class="actions">${FILL}${btn("cancel", "Cancel")}${btn("quit", "Quit KaizeNotch", "danger")}</div></div>`,
  add: () => `<div class="form"><h2>New ${esc(cat(ui.tab).label)} activity</h2>
    <div class="row"><input type="text" id="newName" maxlength="${MAX_NAME}" placeholder="Name of the activity" aria-label="Name of the activity" value="${esc(ui.newName)}">${btn("cancel", "Cancel")}${btn("saveadd", "Add", "primary")}</div>${problemHTML(ui.addProblem)}</div>`,
  cat: () => `<div class="form"><h2>New tab</h2>
    <div class="row"><input type="text" id="catName" maxlength="16" placeholder="e.g. Quran Club" aria-label="Name of the tab" value="${esc(ui.catName)}">${btn("cancel", "Cancel")}${btn("savecat", "Add tab", "primary")}</div>${problemHTML(ui.catProblem)}</div>`,
  edit: () => {
    const e = ui.edit, opts = S.categories.map((c) => `<option value="${esc(c.key)}" ${c.key === e.category ? "selected" : ""}>${esc(c.label)}</option>`).join("");
    const step = (act, value, what) => `<span class="step">${iconBtn(act + "-", "−", "Less " + what)}<b>${value} min</b>${iconBtn(act + "+", "+", "More " + what)}</span>`;
    return `<div class="form">
      ${field("Name", "editName", "text", e.name, "Name of the activity", MAX_NAME)}
      <div class="row"><span class="label">Focus</span>${step("min", e.minutes, "focus")}<span class="label second">Break</span>${step("brk", e.breakMinutes, "break")}</div>
      <div class="row"><label class="label" for="editCat">Tab</label><select id="editCat">${opts}</select></div>
      ${field("Choices", "editOptions", "text", e.options, "e.g. Subuh, Zohor, Asar (optional)", 200)}
      ${e.category !== "academic" ? `<div class="row"><label class="label" for="editHabit">Habit</label><label class="check"><input type="checkbox" id="editHabit" ${e.isHabit ? "checked" : ""}> Counts toward a perfect day (off = time only)</label></div>` : ""}
      ${problemHTML(ui.editProblem)}
      <div class="actions">${btn("ask", "Delete…", "remove", ' data-what="subject"')}${FILL}${btn("cancel", "Cancel")}${btn("save", "Save", "primary")}</div></div>`;
  },
  choose: () => {
    const s = ui.choosing, d = doneSet();
    return `<div class="form"><h2>${esc(s.name)}: ${ui.choosingTick ? "which one did you do?" : "which one now?"}</h2>
      <div class="choices">${s.options.map((o) => `<button class="btn" data-act="choose" data-opt="${esc(o)}">${d.has(s.name + "|" + o) ? ICON.check + '<span class="sub">' + esc(o) + "</span>" : esc(o)}</button>`).join("")}</div>
      <div class="actions">${FILL}${btn("cancelchoose", "Cancel")}</div></div>`;
  },
};

// A redraw replaces the buttons and fields: the one in use gets the focus back, with its cursor, and what
// was scrolled stays where it was
function hook(el) {
  if (!el || !el.closest || !el.closest("#panel")) return "";
  if (el.id) return "#" + el.id;
  if (!el.dataset.act) return "";
  return "#panel " + ["act", "what", "key", "name", "opt", "kind", "sound", "aud", "mode"].filter((k) => k in el.dataset).map((k) => `[data-${k}="${CSS.escape(el.dataset[k])}"]`).join("");
}
function redraw(box, html) {
  const active = document.activeElement, was = hook(active), sel = active && typeof active.selectionStart === "number" ? [active.selectionStart, active.selectionEnd] : null;
  const scrolled = [".mid", ".plist"].map((q) => { const el = box.querySelector(q); return el ? el.scrollTop : 0; });
  box.innerHTML = html;
  [".mid", ".plist"].forEach((q, i) => { const el = box.querySelector(q); if (el) el.scrollTop = scrolled[i]; });
  const again = was && document.querySelector(was);
  if (again && again !== document.activeElement) {
    again.focus({ preventScroll: true });
    if (sel && again.setSelectionRange) { try { again.setSelectionRange(sel[0], sel[1]); } catch (_) { /* not a text field */ } }
  }
  return again ? "" : was;          // the button that had the focus and is gone
}
// The tab strip fades at an edge that has more behind it
function fadeTabs() {
  const t = document.querySelector("#panel .tabs");
  if (!t) return;
  t.classList.toggle("more-l", t.scrollLeft > 2);
  t.classList.toggle("more-r", t.scrollLeft + t.clientWidth < t.scrollWidth - 2);
}
let lastForm = "", lastView = "", lost = "", opener = "";
function renderPanel() {
  if (ui.tab === PEOPLE_TAB && !account.signedIn) leavePeople();   // logged out somewhere else
  if (ui.tab === AI_TAB && !nine.connected) leaveAI();
  const open = formOpen(), form = open ? FORMS[open.split(":")[0]]() : "";
  // an offer sits above the tiles; every other form takes the place of tabs, tiles and foot until it is closed
  const alone = form && open !== "offer" && !(open === "nine" && ui.nine.offer);
  const said = ui.flash ? `<div class="say" role="status">${esc(ui.flash)}</div>` : problemHTML(ui.problem);
  const content = ui.menu ? menuHTML() : onPeople() ? peopleTabHTML() : onAI() ? aiTabHTML() : gridHTML();
  const old = document.querySelector("#panel .tabs"), keep = old ? old.scrollLeft : 0;
  const gone = redraw($("#panel"), GRIP + gotHTML() + statusHTML() + (alone ? `<div class="mid">${form}${said}</div>` : `${tabsHTML()}<div class="mid">${form}${content}</div>${footHTML()}`));
  const strip = document.querySelector("#panel .tabs"), mid = document.querySelector("#panel .mid");
  if (strip) {
    strip.scrollLeft = keep;
    const on = strip.querySelector(".tab.on"), left = on ? on.offsetLeft - strip.offsetLeft : 0;
    if (on && (left - 30 < strip.scrollLeft || left + on.offsetWidth + 30 > strip.scrollLeft + strip.clientWidth)) strip.scrollLeft = left + on.offsetWidth / 2 - strip.clientWidth / 2;
    fadeTabs();
  }
  const names = [...document.querySelectorAll("#panel .tile .name")], long = names.map((n) => n.scrollWidth > n.clientWidth);
  names.forEach((n, i) => { if (long[i]) n.closest(".tile").classList.add("long"); });
  const view = open + ui.tab + ui.menu;
  if (view !== lastView) mid.scrollTop = 0;
  lastView = view;
  // The keyboard's place: a button that opened a form is gone with the tiles, so the focus goes into the
  // form, and back to that button (or the three dots) when the form is closed
  if (gone) lost = gone; else if (document.activeElement !== document.body) lost = "";
  if (open !== lastForm && lost) {
    if (alone && !lastForm) opener = lost;
    const to = alone ? mid.querySelector('[data-act="keep"]') || mid.querySelector("input:not([readonly]), button, select") : document.querySelector(opener || "#none") || document.querySelector('#panel [data-act="more"]');
    if (to) { to.focus({ preventScroll: true }); lost = ""; }
  }
  lastForm = open;
}

// Tell the shared page what is running right now (Rust sends it only if sharing is on and allowed).
// Called from render(), so every start, pause, stop and break is covered; sent only when it changes.
let lastNow = "", nowSent = Promise.resolve();
function tellNow() {
  const t = run || rest;
  const status = !t ? { state: "idle" } : {
    state: t.paused ? "paused" : run ? "running" : "break",
    name: t.name, detail: (run && run.detail) || undefined,
    color: run ? cat(run.category).color : undefined,
    category: run ? cat(run.category).label : undefined,   // for the People list, which never gets the name
    remaining: Math.round(t.remaining), planned: run ? run.planned : Math.round((t.total || 0) / 60),
  };
  const key = !t ? "idle" : [status.state, status.name, status.detail, Math.round(t.endAt / 1000), t.paused ? Math.round(t.remaining) : ""].join("|");
  if (key === lastNow) return;
  lastNow = key;
  lastNowAt = Date.now();
  // not delivered: forget that it was said, so the next redraw or heartbeat says it again
  nowSent = invoke("share_now", { status }).catch(() => { if (lastNow === key) lastNow = ""; });
}
// While a timer runs the status is repeated every 30 seconds: one lost message cannot leave the
// shared page blank for a whole session, and the page's countdown stays in step.
let lastNowAt = 0;
function heartbeat() {
  if (Date.now() - lastNowAt > 30000) { lastNow = ""; tellNow(); }
}
// Before quitting: give the "nothing is running" message a moment to go out
const nowSettled = () => { tellNow(); return Promise.race([nowSent, new Promise((r) => setTimeout(r, 1500))]); };

function render() {
  tellNow();
  $("#notch").classList.toggle("collapsed", !ui.open);
  renderPill();
  if (ui.open) {
    renderPanel();
    fit();
    // a form was closed (Save, Cancel, Esc) while the mouse was elsewhere: do not stay open forever
    if (!hovering && !dragging && !typing() && !ui.choosing) {
      clearTimeout(collapseTimer);
      collapseTimer = setTimeout(closePanel, 1200);
    }
  }
}

// Pick up a new day (the "today" numbers) and anything changed in the files, without a redraw if nothing did
async function refreshState() {
  try {
    const fresh = await invoke("get_state");
    if (JSON.stringify(fresh) !== JSON.stringify(S)) { S = fresh; render(); }
  } catch (_) { /* try again next time */ }
}

// Only the numbers, every 250 ms, so typing and hovering are never interrupted
let lastTick = "";
function renderClockOnly() {
  const t0 = run || rest;
  if (!t0) return;
  heartbeat();
  const text = clock(t0.remaining), tint = clockTint(), stamp = text + tint;
  if (stamp === lastTick) return;                 // four ticks a second, one change a second
  lastTick = stamp;
  syncGlow();
  setAll("[data-clock]", text);
  document.querySelectorAll("[data-clock]").forEach((el) => el.parentElement.style.setProperty("--t", tint));   // nearly done: orange, then red
  if (text.length !== lastLength) { lastLength = text.length; syncPillWidth(); }                             // 100:00 -> 99:59
}
let lastLength = 5;

// The shape (#notch) is the pill unless --w / --h are set; CSS moves it between sizes on a spring
const PANEL_W = 440;
function setShape(w, h) {
  const n = $("#notch");
  if (w) { n.style.setProperty("--w", w + "px"); n.style.setProperty("--h", h + "px"); }
  else { n.style.removeProperty("--w"); n.style.removeProperty("--h"); }
}

// Make the shape as tall as the panel. Growing: the window gets room first, then the shape grows
// into it. Shrinking: the shape shrinks first, then the window gives the room back.
let fitToken = 0;
let closing = false;
function fit() {
  requestAnimationFrame(async () => {
    if (!ui.open || closing) return;
    const panel = $("#panel"), mid = panel.querySelector(".mid");
    const want = Math.ceil(panel.offsetHeight + (mid ? mid.scrollHeight - mid.clientHeight : 0));   // all of it, also what is scrolled away
    if (want === lastHeight) return;
    const growing = want > lastHeight;
    lastHeight = want;
    const mine = ++fitToken;
    if (growing) {
      const got = await invoke("set_expanded", { expanded: true, height: want }).catch(() => want);
      if (mine !== fitToken || !ui.open || closing) return;
      // a small screen allows less: the middle scrolls, the tabs and the foot stay
      if (got && got < want) panel.style.setProperty("--room", got + "px"); else panel.style.removeProperty("--room");
      setShape(PANEL_W, Math.min(want, got || want));
    } else {
      setShape(PANEL_W, want);
      setTimeout(() => { if (mine === fitToken && ui.open && !closing) invoke("set_expanded", { expanded: true, height: want }); }, 700);
    }
  });
}

function focusFirstInput() {
  requestAnimationFrame(() => {
    const el = document.querySelector("#panel input[type=text]");
    if (el) { invoke("focus_window"); el.focus(); el.setSelectionRange(el.value.length, el.value.length); }
  });
}

// ---------- open / close ----------
let dragging = false;   // the system is moving the window: do not open, close or resize it meanwhile
let openTimer = null;
let hovering = false;
let overGrip = false;   // the mouse is on the pill's grip (its left end): the panel stays shut, so the pill can be dragged

// Is this point (page pixels) on the grip of the closed pill? A little wider than the dots, for an easy aim.
const GRIP_ZONE = 20;
const PILL_REACH = 42;
function gripAt(x, y) {
  if (ui.open) return false;
  const r = $("#pill").getBoundingClientRect();
  return x >= r.left - 6 && x <= r.left + GRIP_ZONE && y >= r.top - 4 && y <= r.bottom + 6;
}

// inside: the mouse is over the window. x, y: where (page pixels), when known. again: act even if nothing changed.
function setHover(inside, x, y, again) {
  if (inside && !ui.open && x !== undefined) {                // in the window's margin beside or below the pill, not on the pill
    const r = $("#notch").getBoundingClientRect();
    if (y > PILL_REACH || x < r.left - 4 || x > r.right + 4) inside = false;
  }
  const was = hovering, wasGrip = overGrip;
  hovering = inside;
  if (!inside) overGrip = false;
  else if (x !== undefined) overGrip = gripAt(x, y);
  $("#notch").classList.toggle("grab", overGrip && !ui.open);
  if (dragging) return;
  // the same news again (the mouse moved inside, or the once-a-second repeat): leave the timers alone
  if (inside && was && wasGrip === overGrip && !again) return;
  clearTimeout(collapseTimer);
  clearTimeout(openTimer);
  $("#notch").classList.toggle("peek", inside && !ui.open);   // it leans toward the mouse first
  if (inside) {
    // on the grip the panel never opens. Elsewhere: a short wait first, so the pill can still be grabbed anywhere
    if (!ui.open && !overGrip) openTimer = setTimeout(() => { if (!dragging && hovering && !overGrip && !ui.open) { openPanel(); } }, 220);
    return;
  }
  // keep it open while typing or picking a choice, even if the mouse wanders off
  if (typing() || ui.choosing) return;
  collapseTimer = setTimeout(closePanel, 350);
}

// The shape grows from the pill to the panel and back (CSS, on a spring) while what is inside comes
// into focus; the window only makes room before and gives it back after.
let nineOffer = false;    // shown the next time the panel is opened, never by itself
function openPanel() {
  if (nineOffer && !ui.nine && !typing() && !ui.choosing) {
    nineOffer = false;
    ui.nine = { address: nine.defaultAddress, password: "", problem: "", busy: false, offer: true };
    invoke("nine_offer_answered").catch(() => {});
  }
  const notch = $("#notch");
  ui.open = true;
  closing = false;
  lastHeight = 0;
 
  lastForm = "";
  notch.classList.remove("closing", "pop", "peek");
  notch.classList.add("opening");
  render();
  setTimeout(() => notch.classList.remove("opening"), 800);
  refreshState();
}

function closePanel() {
  if (typing() || ui.choosing) return;   // started typing in the meantime
  if (!ui.open || closing) return;
  const notch = $("#notch");
  closing = true;
  fitToken++;
  notch.classList.remove("opening");
  notch.classList.add("closing");
  setShape(0);                            // back to the pill's size
  setTimeout(() => {
    closing = false;
    if (hovering && !dragging) {          // the mouse came back: open again
      notch.classList.remove("closing");
      lastHeight = 0;
      fit();
      return;
    }
    ui.open = ui.menu = false;
    ui.problem = "";
    lastHeight = 0;
    notch.classList.remove("closing");
    render();
    invoke("set_expanded", pillSize());
  }, 430);
}
// Rust says where the mouse is in screen pixels from the window's corner; the page thinks in its own pixels
listen("hover", (e) => { const p = e.payload;
  if (p && typeof p === "object") setHover(!!p.inside, p.x / (window.devicePixelRatio || 1), p.y / (window.devicePixelRatio || 1));
  else setHover(!!p); });
document.addEventListener("mouseenter", (ev) => setHover(true, ev.clientX, ev.clientY));
document.documentElement.addEventListener("mouseleave", () => setHover(false));
// when the page does see the mouse itself, it knows at once when it goes onto or off the grip
document.addEventListener("mousemove", (ev) => { if (!dragging && !ui.open) setHover(true, ev.clientX, ev.clientY); });

// ---------- clicks and keys ----------
document.addEventListener("click", async (ev) => {
  const el = ev.target.closest("[data-act]");
  if (!el) return;
  ev.stopPropagation();
  const act = el.dataset.act, name = el.dataset.name, s = name ? subjectNamed(name) : null;
  switch (act) {
    case "tap":
      if (!s) return;
      if (s.options && s.options.length) { ui.choosing = s; ui.choosingTick = false; render(); } else start(s);
      break;
    case "tick":
      if (!s) return;
      if (s.options && s.options.length) { ui.choosing = s; ui.choosingTick = true; render(); } else await checkIn(s);
      break;
    case "choose": {
      const s2 = ui.choosing, opt = el.dataset.opt;
      if (ui.choosingTick) await checkIn(s2, opt); else start(s2, opt);
      break;
    }
    case "cancelchoose": ui.choosing = null; render(); break;
    case "edit": if (s) beginEdit(s); break;
    case "pause": togglePause(); break;
    case "stop": await stop(false); break;
    case "skip": endBreak(false); break;
    case "tab": ui.tab = el.dataset.key; ui.adding = ui.menu = false; if (onAI()) { showAI(); break; } render(); if (onPeople()) loadPeople(); break;
    case "more": ui.menu = !ui.menu; render(); break;
    case "ask": ui.asking = el.dataset.what; ui.askProblem = ""; render(); break;
    case "keep": ui.asking = null; render(); break;
    case "rmcat": await removeCategory(ui.tab); break;
    case "add": cancelEdit(); ui.adding = true; render(); focusFirstInput(); break;
    case "saveadd": await addSubject(); break;
    case "addcat": cancelEdit(); ui.addingCat = true; ui.catName = ""; ui.catProblem = ""; render(); focusFirstInput(); break;
    case "savecat": await addCategory(); break;
    case "cancel": cancelEdit(); break;
    case "save": await saveEdit(); break;
    case "delete": await removeSubject(ui.editing); break;
    case "min+": ui.edit.minutes = Math.min(180, (Math.floor(ui.edit.minutes / 5) + 1) * 5); render(); break;
    case "min-": ui.edit.minutes = Math.max(1, Math.floor((ui.edit.minutes - 1) / 5) * 5); render(); break;
    case "brk+": ui.edit.breakMinutes = Math.min(60, ui.edit.breakMinutes + 1); render(); break;
    case "brk-": ui.edit.breakMinutes = Math.max(0, ui.edit.breakMinutes - 1); render(); break;
    case "pray": {
      cancelEdit();
      const cur = S.prayer.settings;
      ui.pray = { ...cur, custom: !S.prayer.cities.some((c) => c.name === cur.city) };
      ui.praying = true;
      render();
      break;
    }
    case "praysave": await savePrayer(); break;
    case "praystart": { const r = reminder(); if (r && r.hit) { prayDismissed = r.key; start(r.hit.s, r.hit.option); } break; }
    case "praytick": { const r = reminder(); if (r && r.hit) await checkIn(r.hit.s, r.hit.option); break; }
    case "praydismiss": { const r = reminder(); if (r) prayDismissed = r.key; render(); break; }
    case "aiform": openNineForm(); break;
    case "aiconnect": await connectNine(); break;
    case "airefresh": invoke("nine_refresh", { force: true }).catch(() => {}); break;
    case "aiopen": invoke("nine_open"); break;
    case "aioff": ui.asking = null; nine = await invoke("nine_disconnect"); leaveAI(); flash("9router disconnected", 3); break;
    case "startup": cancelEdit(); ui.startup = true; render(); break;
    case "autoyes": await setStartup(true); break;
    case "autolater":
      try { S = await invoke("dismiss_autostart_offer"); } catch (_) { /* asked again next time */ }
      render();
      break;
    case "report": invoke("open_report"); break;
    case "update": invoke("open_update"); break;
    case "checkupdate": {
      if (checking) break;
      checking = true;
      render();
      let said = "";
      try {
        update = await invoke("check_update");
        if (!update) said = "You have the latest version";
      } catch (e) {
        said = String(e);
      }
      checking = false;
      if (said) flash(said, 4); else render();
      break;
    }
    case "askquit": cancelEdit(); ui.quitting = true; render(); break;
    case "quit": try { if (run) await stop(false); rest = null; await nowSettled(); } finally { invoke("quit_app"); } break;
    case "share":
      cancelEdit();
      ui.sharing = true;
      share = await invoke("share_info");
      render();
      break;
    case "sharestart":
      share = { ...share, state: "working", error: null };
      render();
      share = await invoke("share_start");
      lastNow = "";              // a link made in the middle of a session shows that session at once
      render();
      break;
    case "sharestop":
      ui.asking = null;
      share = { ...share, state: "working", error: null };
      render();
      share = await invoke("share_stop");
      render();
      break;
    case "people": {
      cancelEdit();
      ui.acct.problem = ui.acct.note = ""; ui.acct.stuck = false; ui.syncOff = false;
      account = await invoke("account_info");
      sync = await invoke("sync_info");
      // logged in: the menu's button goes to the People tab; "Account" on that tab opens the form
      if (account.signedIn && !el.closest(".links")) { ui.tab = PEOPLE_TAB; render(); loadPeople(); break; }
      ui.people = true;
      render();
      break;
    }
    case "synckeep": ui.syncOff = false; render(); break;
    case "syncforget": await setSync(false, true); break;
    case "nudgepick": ui.acct.problem = ""; ui.nudgeText = ""; ui.nudgeTo = ui.nudgeTo === el.dataset.name ? null : el.dataset.name; render();
      { const box = document.querySelector("#panel .pnudge"); if (box) box.scrollIntoView({ block: "nearest" }); } break;
    case "nudgetext": await sendOwn(el.dataset.name); break;
    case "voiceuse": localStorage.setItem("nudgeVoice", "1"); if (myVoice()) playWav(myVoice()).catch(() => {}); render(); break;
    case "voicepick": ui.picking = true; voiceFile.click(); break;
    case "voicedrop": ui.asking = null; await acct(async () => { account = await invoke("account_voice", { wav: null }); forgetVoice(); }); break;
    case "gotplay": if (ui.got) playWav(ui.got.wav).catch(() => {}); break;
    case "gotclose": ui.got = null; render(); break;
    case "nudgesound": pickNudgeSound(Number(el.dataset.sound)); break;
    case "nudge": await sendNudge(el.dataset.name, Number(el.dataset.kind)); break;
    case "acmode": ui.acct.mode = el.dataset.mode; ui.acct.problem = ui.acct.note = ""; ui.acct.password = ""; render(); break;
    case "acsure": ui.acct.sure = true; render(); break;
    case "acnotsure": ui.acct.sure = false; render(); break;
    case "peopleweb": invoke("people_open"); break;
    case "aud": await pickAudience(el.dataset.aud); break;
    case "audadd": await addAllowed(); break;
    case "audremove": await removeAllowed(el.dataset.name); break;
    case "aclogin": case "accreate": case "acconfirm": case "acresend": case "acforgot": case "acreset": case "aclogout": case "acdelete": case "acrename":
      await acctActions[act]();
      break;
    case "sharecopy": await invoke("share_copy"); flash("Link copied", 3); break;
    case "shareopen": invoke("share_open"); break;
  }
});

// Inputs keep their text in ui.* so a re-render never loses what was typed
document.addEventListener("input", (ev) => {
  const t = ev.target;
  if (t.id === "newName") ui.newName = t.value;
  if (t.id === "catName") ui.catName = t.value;
  if (t.id === "editName") ui.edit.name = t.value;
  if (t.id === "editOptions") ui.edit.options = t.value;
  if (t.id === "editHabit") ui.edit.isHabit = t.checked;
  if (t.id === "editCat") { ui.edit.category = t.value; render(); }
  if (t.id === "audAdd") ui.audAdd = t.value;
  if (t.id === "nudgeText") ui.nudgeText = t.value;
  if (t.id === "aiAddr" && ui.nine) ui.nine.address = t.value;
  if (t.id === "aiPass" && ui.nine) ui.nine.password = t.value;
  if (t.id === "acName") ui.acct.name = t.value;
  if (t.id === "acNew") {      // the Change button wakes up when the name is a different one
    ui.acct.newName = t.value;
    const b = document.querySelector('[data-act="acrename"]');
    if (b) b.disabled = t.value.trim() === account.username;
  }
  if (t.id === "acEmail") ui.acct.email = t.value;
  if (t.id === "acPass") ui.acct.password = t.value;
  if (t.id === "acCode") ui.acct.code = t.value;
  if (t.id === "prayOn") ui.pray.enabled = t.checked;
  if (t.id === "prayHanafi") ui.pray.hanafi = t.checked;
  if (t.id === "prayMethod") ui.pray.method = t.value;
  if (t.id === "prayName") ui.pray.city = t.value;
  if (t.id === "prayLat") ui.pray.lat = t.value;
  if (t.id === "prayLon") ui.pray.lon = t.value;
  if (t.id === "prayCity") {
    // a city from the list brings its coordinates and its usual method; "somewhere else" opens the fields
    const c = S.prayer.cities.find((x) => x.name === t.value);
    if (c) ui.pray = { ...ui.pray, custom: false, city: c.name, lat: c.lat, lon: c.lon, method: c.method };
    else ui.pray = { ...ui.pray, custom: true, city: ui.pray.custom ? ui.pray.city : "" };
    render();
  }
});
document.addEventListener("change", async (ev) => {
  if (ev.target.id === "shareSessions") {
    share = await invoke("share_set_sessions", { on: ev.target.checked });
    render();
  }
  if (ev.target.id === "shareLive") {
    share = await invoke("share_set_live", { on: ev.target.checked });
    lastNow = "";            // turned on in the middle of a session: send it now
    render();
  }
  if (ev.target.id === "editHabit") ui.edit.isHabit = ev.target.checked;
  if (ev.target.id === "aiPick") { ev.target.blur(); nine = await invoke("nine_on_pill", { choice: ev.target.value }); render(); }
  if (ev.target.id === "aiGlow") { nine = await invoke("nine_glow", { on: ev.target.checked }); render(); }
  if (ev.target.id === "syncOn") await setSync(ev.target.checked, false);
  if (ev.target.id === "autoOn") await setStartup(ev.target.checked);
  if (ev.target.id === "allowCustom") {
    const on = ev.target.checked;
    await acct(async () => { account = await invoke("account_custom", { on }); });
  }
  if (ev.target.id === "showDetail") {
    try { account = await invoke("account_detail", { on: ev.target.checked }); lastNow = ""; }   // say it at once
    catch (err) { ui.acct.problem = String(err); }
    render();
  }
});
document.addEventListener("keydown", async (ev) => {
  const id = ev.target.id;
  if (ev.key === "Escape") { ui.choosing = null; cancelEdit(); return; }
  if (ev.key !== "Enter") return;
  if (id === "acName" || id === "acEmail" || id === "acPass" || id === "acCode") {
    const m = ui.acct.mode;
    await acctActions[m === "signup" ? "accreate" : m === "code" ? "acconfirm" : m === "reset" ? "acreset" : "aclogin"]();
  }
  else if (id === "aiAddr" || id === "aiPass") await connectNine();
  else if (id === "acNew") { if ((ui.acct.newName || "").trim() && ui.acct.newName.trim() !== account.username) await acctActions.acrename(); }
  else if (id === "nudgeText") { if (ui.nudgeTo) await sendOwn(ui.nudgeTo); }
  else if (id === "audAdd") await addAllowed();
  else if (id === "newName") await addSubject();
  else if (id === "catName") await addCategory();
  else if (id === "editName" || id === "editOptions") await saveEdit();
  else if (id === "prayName" || id === "prayLat" || id === "prayLon") await savePrayer();
});
document.addEventListener("contextmenu", (ev) => ev.preventDefault());
// Clicked away to another app with an empty "new activity" or "new tab" box open: close it, so the panel can close
window.addEventListener("blur", () => {
  if ((ui.adding && !ui.newName.trim()) || (ui.addingCat && !ui.catName.trim())) cancelEdit();
});
// A mouse wheel scrolls the tab strip sideways (it has no scroll bar)
document.addEventListener("wheel", (ev) => {
  const strip = ev.target.closest && ev.target.closest(".tabs");
  if (strip && strip.scrollWidth > strip.clientWidth && Math.abs(ev.deltaY) > Math.abs(ev.deltaX)) { strip.scrollLeft += ev.deltaY; ev.preventDefault(); }
}, { passive: false });

document.addEventListener("scroll", (ev) => { if (ev.target.classList && ev.target.classList.contains("tabs")) fadeTabs(); }, true);

// Dragging: hold the pill (its grip at the left end never opens the panel), or the grip at the top left
// of the panel, and move the mouse
document.addEventListener("mousedown", (ev) => {
  if (ev.button !== 0) return;
  if (ev.target.closest("[data-drag]") || ev.target.closest("#pill")) {
    ev.preventDefault();
    if (ev.detail >= 2 && ev.target.closest("[data-drag]")) { invoke("reset_position"); return; }
    dragging = true;
    jellyStart();
    $("#notch").classList.add("dragging");
    lastMoved = Date.now();
    clearTimeout(openTimer);
    clearTimeout(collapseTimer);
    invoke("drag_window");
  }
});
// The drag is over when the mouse is seen again with no button held
function dragDone() {
  dragging = false;
  jelly.held = false;                     // let go: it springs back into shape
  $("#notch").classList.remove("dragging");
  invoke("drag_done");                    // near the top edge it docks
  setHover(hovering, undefined, undefined, true);
}
function dragEnded(ev) {
  if (!dragging || ev.buttons !== 0) return;
  dragDone();
}
// Fallback if the page never sees the mouse again: the window has stopped moving for a while
let lastMoved = 0;
listen("moved", (e) => { lastMoved = Date.now(); if (e.payload && typeof e.payload.x === "number") jellyMoved(e.payload); });

// ---------- a living shape while it is dragged ----------
// Held, the shape is pinched a little smaller. Moving, it leans back against the movement and
// stretches along it; the faster, the more. Let go, it springs back and wobbles to rest. All of it
// stays inside the window (which is exactly the shape's size), so nothing is ever cut off.
const jelly = { held: false, have: false, x: 0, y: 0, t: 0, vx: 0, vy: 0, raf: 0, last: 0,
  skew: 0, skewV: 0, rot: 0, rotV: 0, sx: 1, sxV: 0, sy: 1, syV: 0 };
const calm = window.matchMedia("(prefers-reduced-motion: reduce)");
function jellyStart() {
  if (calm.matches) return;
  jelly.held = true; jelly.have = false; jelly.vx = jelly.vy = 0;
  if (!jelly.raf) { jelly.last = performance.now(); jelly.raf = requestAnimationFrame(jellyStep); }
}
// The window moved to x, y (screen pixels): how fast, in page pixels a second (smoothed)
function jellyMoved(p) {
  const now = performance.now();
  if (jelly.have) {
    const dt = Math.max(8, now - jelly.t) / 1000, k = 1 / (window.devicePixelRatio || 1);
    jelly.vx += ((p.x - jelly.x) * k / dt - jelly.vx) * 0.45;
    jelly.vy += ((p.y - jelly.y) * k / dt - jelly.vy) * 0.45;
  }
  jelly.x = p.x; jelly.y = p.y; jelly.t = now; jelly.have = true;
}
// Where the shape wants to be for this speed: [lean (deg), turn (deg), width, height]
function jellyTarget(vx, vy, held, open) {
  if (!held) return [0, 0, 1, 1];
  const amount = open ? 0.4 : 1;            // the open panel is big: it does less of it
  const base = open ? 0.955 : 0.84;         // squeezed while held (this is the room the stretch uses)
  const speed = Math.hypot(vx, vy), along = Math.min(speed / 700, 1);   // an ordinary drag already shows all of it
  const h = speed > 1 ? Math.abs(vx) / speed : 0, v = speed > 1 ? Math.abs(vy) / speed : 0;
  const clamp = (n, lim) => Math.max(-lim, Math.min(lim, n));
  return [clamp(-vx / 28, 24) * amount, clamp(vx / 900, 1) * amount,
    base * (1 + (0.19 * h - 0.16 * v) * along * amount), base * (1 + (0.24 * v - 0.22 * h) * along * amount)];
}
function jellyStep(now) {
  const dt = Math.min(0.032, (now - jelly.last) / 1000);
  jelly.last = now;
  if (now - jelly.t > 70) { jelly.vx *= 0.8; jelly.vy *= 0.8; }     // the hand stopped: the lean eases off
  const [skew, rot, sx, sy] = jellyTarget(jelly.vx, jelly.vy, jelly.held, ui.open);
  // let go: one kick, so it lands with a squash before it settles
  if (!jelly.held && jelly.wasHeld) { jelly.sxV += 1.6; jelly.syV -= 2.2; }
  jelly.wasHeld = jelly.held;
  // springs with little damping: they overshoot and wobble for a while before they settle
  const spring = (pos, vel, to, k, d) => { const a = (to - jelly[pos]) * k - jelly[vel] * d; jelly[vel] += a * dt; jelly[pos] += jelly[vel] * dt; };
  spring("skew", "skewV", skew, 170, 7.5); spring("rot", "rotV", rot, 170, 7.5);
  spring("sx", "sxV", sx, 230, 9); spring("sy", "syV", sy, 230, 9);
  const body = $("#body"), pill = $("#pill");
  const still = !jelly.held && Math.abs(jelly.skew) < 0.05 && Math.abs(jelly.skewV) < 0.5 && Math.abs(jelly.sx - 1) < 0.002 && Math.abs(jelly.sxV) < 0.02
    && Math.abs(jelly.sy - 1) < 0.002 && Math.abs(jelly.syV) < 0.02;
  if (still || calm.matches) {
    body.style.transform = ""; pill.style.translate = "";
    Object.assign(jelly, { raf: 0, skew: 0, skewV: 0, rot: 0, rotV: 0, sx: 1, sxV: 0, sy: 1, syV: 0, wasHeld: false });
    return;
  }
  // Never wider than the window (a lean pushes the corners out sideways, so that is taken off the
  // width); a little taller is fine (there is room below).
  const w = body.offsetWidth || 200, hgt = body.offsetHeight || 36, tall = Math.min(jelly.sy, 1.06);
  const reach = hgt * tall * Math.tan(Math.abs(jelly.skew) * Math.PI / 180) / w;
  const wide = Math.max(0.5, Math.min(jelly.sx, 1 - reach));
  body.style.transform = `skewX(${jelly.skew.toFixed(2)}deg) rotate(${jelly.rot.toFixed(2)}deg) scale(${wide.toFixed(4)}, ${tall.toFixed(4)})`;
  // what is written on it slides back a little, as if it had weight
  pill.style.translate = ui.open ? "" : `${Math.max(-9, Math.min(9, -jelly.vx / 110)).toFixed(1)}px 0`;
  jelly.raf = requestAnimationFrame(jellyStep);
}
setInterval(() => {
  if (dragging && Date.now() - lastMoved > 900) dragDone();
}, 300);
document.addEventListener("mousemove", dragEnded);
document.addEventListener("mouseup", dragEnded);

// Tray -> Quit: save a running session first (the ✕ does the same)
listen("quit-request", async () => {
  try { if (run) await stop(false); rest = null; await nowSettled(); } finally { invoke("quit_app"); }
});
// KaizeNotch was opened again while it is already running: wave, so the pill is easy to find
listen("poke", () => {
  const notch = $("#notch");
  notch.classList.remove("pop");
  void notch.offsetWidth;
  notch.classList.add("pop");
  setTimeout(() => notch.classList.remove("pop"), 750);
});
setInterval(() => { if (!run && !rest) refreshState(); }, 5 * 60000);
// A pill left open for days still hears of a new version: ask again every six hours
setInterval(async () => {
  const v = await invoke("latest_version").catch(() => null);
  if (v && v !== update) { update = v; render(); }
}, 6 * 3600000);
// At the top edge of the screen the shape is drawn as part of the edge, like a notch
// See-through background (tray menu > Transparent). On unless the owner switched it off.
const setGlass = (on) => $("#notch").classList.toggle("glass", on !== false);
listen("glass", (e) => setGlass(e.payload));
const setDocked = (d) => $("#notch").classList.toggle("docked", !!d);
listen("docked", (e) => setDocked(e.payload));
invoke("is_docked").then(setDocked).catch(() => {});
// Sharing was changed in the tray menu, or a page that had to go is gone: a button being pressed is not
// rebuilt under the mouse, and half-typed words stay
listen("share", (e) => { share = e.payload; if (!ui.open || pressing || (typing() && !ui.sharing)) renderPill(); else render(); });
// Sessions of my other devices came in: today's minutes and ticks change with them
listen("sync", async (e) => {
  sync = e.payload.sync;
  if (e.payload.added) S = await invoke("get_state").catch(() => S);
  if (!ui.open || pressing || typing()) renderPill(); else render();
});
// Start with Windows was changed in the tray menu: the panel picks it up
listen("autostart", () => refreshState());

// ---------- go ----------
(async () => {
  S = await invoke("get_state");
  setGlass(S.transparent);
  share = await invoke("share_info");
  account = await invoke("account_info").catch(() => account);
  nine = await invoke("nine_info").catch(() => nine);
  render();
  invoke("speed_page_ready", { ms: performance.now() }).catch(() => {});   // for the speed log (perf/speed.ipynb)
  update = await invoke("latest_version").catch(() => null);
  if (update) render();
  // a 9router is running on this computer: offered once, ever. Not over the start-with-Windows question.
  if (!nine.connected && !(S.autostart && S.autostart.ask) && await invoke("nine_should_offer").catch(() => false)) nineOffer = true;
})();
