#!/usr/bin/env node
// notvscode and VS Code under the same extreme work, one after the other, on the same screen.
//
//   node scripts/bench-vscode/compare.mjs --notvscode <binary built with --features probe>
//     --vscode <Visual Studio Code.app> --fixtures <dir of perf-gate fixtures> --work <dir>
//     [--runs 3] [--only scroll-code,typing] [--out results.json]
//     [--wait-mins 45] [--resume]
//
// See README.md here. Windows open on the screen and take the keyboard: leave the Mac alone.
// Both apps get a home folder and a profile of their own; nothing of the user's is read.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const args = Object.fromEntries(
  process.argv.slice(2).join(' ').split(/(?:^|\s)--/).filter(Boolean).map((a) => {
    const at = a.indexOf(' ');
    return at < 0 ? [a, ''] : [a.slice(0, at), a.slice(at + 1).trim()];
  }),
);
for (const need of ['notvscode', 'vscode', 'fixtures', 'work']) {
  if (!args[need]) {
    console.error(`compare.mjs: --${need} is missing`);
    process.exit(2);
  }
}
const RUNS = Number(args.runs ?? 3);
const WORK = path.resolve(args.work);
if (WORK === '/' || fs.existsSync(WORK) && fs.realpathSync(WORK) === fs.realpathSync(os.userInfo().homedir)) {
  console.error('compare.mjs: refusing this --work');
  process.exit(2);
}
const WINDOW = { x: 40, y: 50, width: 1400, height: 820 };
const HZ = 120;
const SCROLL_MS = 10_000;
const KEYS = 1000;
const HOLD_SECS = 10;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (v) => {
  const s = v.filter(Number.isFinite).sort((a, b) => a - b);
  if (!s.length) return undefined;
  return s.length % 2 ? s[(s.length - 1) / 2] : (s[s.length / 2 - 1] + s[s.length / 2]) / 2;
};

// ---- the files ---------------------------------------------------------------------------------
const files = path.join(WORK, 'files');
fs.rmSync(files, { recursive: true, force: true });
fs.mkdirSync(path.join(files, 'tabs'), { recursive: true });
const lines = fs.readFileSync(path.join(args.fixtures, 'lines-100000-v1.rs'), 'utf8').split('\n');
const CODE = path.join(files, 'code.rs');
fs.writeFileSync(CODE, lines.slice(0, 12_000).join('\n') + '\n');
for (let i = 0; i < 50; i++) {
  const name = `tab${String(i).padStart(2, '0')}.rs`;
  fs.writeFileSync(path.join(files, 'tabs', name), lines.slice(i * 1000, (i + 1) * 1000).join('\n') + '\n');
}
const MILLION = path.join(args.fixtures, 'million-lines-v1.rs');
const HUGE = path.join(args.fixtures, 'one-gb-v1.rs');

const SCENARIOS = {
  'one-file': { ours: 'open-1gb', file: CODE },
  'fifty-tabs': { ours: 'tabs', file: path.join(files, 'tabs') },
  'one-gb': { ours: 'open-1gb', file: HUGE },
  'scroll-code': { ours: 'scroll', file: CODE },
  'scroll-million': { ours: 'scroll', file: MILLION },
  typing: { ours: 'typing', file: CODE },
};
const only = args.only ? args.only.split(',') : Object.keys(SCENARIOS);

// Both apps would ask before they open 1 GB; that question is turned off in both.
const SHARED = { 'workbench.editorLargeFileConfirmation': 4096, 'workbench.startupEditor': 'none' };
const VSCODE_SETTINGS = {
  ...SHARED,
  // Nothing that reaches for the network or opens a page of its own while it is measured.
  'telemetry.telemetryLevel': 'off',
  'update.mode': 'none',
  'extensions.autoUpdate': false,
  'extensions.autoCheckUpdates': false,
  'workbench.enableExperiments': false,
  'window.restoreWindows': 'none',
};

// ---- running and sampling ----------------------------------------------------------------------
const running = new Set();
function tree(pid) {
  const rows = execFileSync('/bin/ps', ['-axo', 'pid=,ppid='], { encoding: 'utf8' });
  const kids = new Map();
  for (const row of rows.trim().split('\n')) {
    const [p, pp] = row.trim().split(/\s+/).map(Number);
    kids.set(pp, [...(kids.get(pp) ?? []), p]);
  }
  const all = [pid];
  for (const p of all) all.push(...(kids.get(p) ?? []));
  return all;
}
/** Ends a program this script started, and what that started: by pid, never by name. */
function end(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  for (const pid of tree(child.pid).reverse()) {
    try {
      process.kill(pid, 'SIGKILL');
    } catch {}
  }
}
function endAll() {
  for (const c of running) end(c);
}
process.on('exit', endAll);
for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => process.exit(130));

function start(bin, argv, env, log) {
  const out = fs.openSync(log, 'w');
  const at = Date.now();
  const child = spawn(bin, argv, { env, stdio: ['ignore', out, out] });
  running.add(child);
  child.gone = new Promise((r) => child.on('exit', (code, signal) => (running.delete(child), r(code ?? signal))));
  const samples = `${log}.samples`;
  spawn('/usr/bin/python3', ['-I', path.join(HERE, 'sampler.py'), String(child.pid), samples], { stdio: 'ignore' });
  return { child, at, samples };
}
function readSamples(file) {
  return fs.readFileSync(file, 'utf8').split('\n').filter(Boolean).flatMap((l) => {
    try {
      return [JSON.parse(l)];
    } catch {
      return [];
    }
  });
}
const peak = (s) => Math.max(...s.map((r) => r.mb));
/** The middle of the last two seconds before `until`. */
const settled = (s, until) => median(s.filter((r) => r.t > until - 2000 && r.t <= until).map((r) => r.mb));
function cpuShare(s, began, to) {
  // An app may be at work before the sampler's first look at it.
  const from = Math.max(began, s[1].t);
  const at = (t) => {
    const i = s.findIndex((r) => r.t >= t);
    if (i <= 0) return NaN;
    const [a, b] = [s[i - 1], s[i]];
    return a.cpu_ms + ((b.cpu_ms - a.cpu_ms) * (t - a.t)) / (b.t - a.t);
  };
  return (100 * (at(to) - at(from))) / (to - from);
}
const isolated = (home, tmp) => ({ HOME: home, CFFIXED_USER_HOME: home, TMPDIR: `${tmp}/`, PATH: '/usr/bin:/bin:/usr/sbin:/sbin', LANG: 'en_US.UTF-8' });
function fresh(name) {
  const dir = path.join(WORK, 'runs', name);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(path.join(dir, 'h'), { recursive: true });
  fs.mkdirSync(path.join(dir, 't'), { recursive: true });
  return dir;
}
const late = (intervals) => intervals.filter((ms) => ms > (1.5 * 1000) / HZ).length;

// ---- notvscode ---------------------------------------------------------------------------------
async function notvscode(name, sc, dir) {
  const user = path.join(dir, 'h/Library/Application Support/notvscode');
  if (fs.existsSync(OURS_TEMPLATE)) {
    fs.rmSync(dir, { recursive: true, force: true });
    fs.cpSync(OURS_TEMPLATE, dir, { recursive: true });
  } else fs.mkdirSync(user, { recursive: true });
  fs.writeFileSync(path.join(user, 'settings.json'), JSON.stringify(SHARED));
  const [out, phases] = [path.join(dir, 'report.json'), path.join(dir, 'phases')];
  const env = {
    ...isolated(path.join(dir, 'h'), path.join(dir, 't')),
    NOTVSCODE_BACKGROUND: '1',
    NOTVSCODE_WINDOW_BOUNDS: [WINDOW.x, WINDOW.y, WINDOW.width, WINDOW.height].join(','),
    NOTVSCODE_PROBE: sc.ours,
    NOTVSCODE_PROBE_FILE: sc.file,
    NOTVSCODE_PROBE_OUT: out,
    NOTVSCODE_PROBE_HZ: String(HZ),
    NOTVSCODE_PROBE_PHASES: phases,
    NOTVSCODE_PROBE_HOLD_SECS: String(HOLD_SECS),
  };
  const { child, at, samples } = start(args.notvscode, [], env, path.join(dir, 'log'));
  const code = await Promise.race([child.gone, sleep(180_000).then(() => 'timeout')]);
  end(child);
  const report = JSON.parse(fs.readFileSync(out, 'utf8'));
  if (code !== 0 || report.error) throw new Error(report.error ?? `ended with ${code}`);
  const m = Object.fromEntries(Object.entries(report.metrics).map(([k, v]) => [k, v.value]));
  const p = Object.fromEntries(fs.existsSync(phases) ? fs.readFileSync(phases, 'utf8').trim().split('\n').map((l) => [l.split(' ')[0], Number(l.split(' ')[1])]) : []);
  const s = readSamples(samples);
  const last = s.at(-1).t;
  if (name === 'typing') return { key_p50_ms: m.keystroke_p50_ms, key_p99_ms: m.keystroke_p99_ms, key_max_ms: m.keystroke_max_ms };
  const memory = { settled_mb: settled(s, last - 300), peak_mb: peak(s), processes: Math.max(...s.map((r) => r.processes)) };
  if (sc.ours === 'scroll') {
    return {
      frames: m.frames, late_frames: m.scroll_1m_dropped_frames, interval_p99_ms: m.interval_p99_ms, interval_max_ms: m.interval_max_ms,
      cpu_percent: cpuShare(s, p['scroll-start'], p['scroll-end']), rows_scrolled: m.frames * 3, ...memory,
    };
  }
  if (sc.ours === 'tabs') return memory;
  return { text_ms: p.text - at, loaded_ms: p.full - at, ...memory };
}

// ---- VS Code -----------------------------------------------------------------------------------
class Page {
  static async open(port, deadline) {
    while (Date.now() < deadline) {
      try {
        const all = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
        const page = all.find((t) => t.type === 'page' && t.url.includes('workbench'));
        if (page) {
          const ws = new WebSocket(page.webSocketDebuggerUrl);
          await new Promise((ok, no) => ((ws.onopen = ok), (ws.onerror = no)));
          return new Page(ws);
        }
      } catch {}
      await sleep(20);
    }
    throw new Error('no VS Code window');
  }
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.waiting = new Map();
    ws.onmessage = (e) => {
      const m = JSON.parse(e.data);
      const w = this.waiting.get(m.id);
      if (!w) return;
      this.waiting.delete(m.id);
      m.error ? w.no(new Error(m.error.message)) : w.ok(m.result);
    };
    ws.onclose = () => {
      for (const w of this.waiting.values()) w.no(new Error('VS Code closed its window'));
    };
  }
  send(method, params = {}) {
    return new Promise((ok, no) => {
      this.waiting.set(++this.id, { ok, no });
      this.ws.send(JSON.stringify({ id: this.id, method, params }));
    });
  }
  async run(expression) {
    const r = await this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result.value;
  }
  async key(key, code, vk, modifiers = 0) {
    const text = modifiers ? undefined : key;
    await this.send('Input.dispatchKeyEvent', { type: text ? 'keyDown' : 'rawKeyDown', key, code, windowsVirtualKeyCode: vk, modifiers, text });
    await this.send('Input.dispatchKeyEvent', { type: 'keyUp', key, code, windowsVirtualKeyCode: vk, modifiers });
  }
}
const freePort = () =>
  new Promise((ok) => {
    const s = net.createServer().listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => ok(port));
    });
  });
const plist = (key) => execFileSync('/usr/libexec/PlistBuddy', ['-c', `Print :${key}`, path.join(args.vscode, 'Contents/Info.plist')], { encoding: 'utf8' }).trim();
const VSCODE_BIN = path.join(args.vscode, 'Contents/MacOS', plist('CFBundleExecutable'));
const TEMPLATE = path.join(WORK, 'vscode-profile');
const OURS_TEMPLATE = path.join(WORK, 'notvscode-profile');

async function startVsCode(dir, argv) {
  const port = await freePort();
  const all = [
    `--user-data-dir=${dir}/u`, `--extensions-dir=${dir}/e`, `--remote-debugging-port=${port}`, '--remote-allow-origins=*',
    // A keychain and secrets of its own: the user's are never asked for.
    '--use-mock-keychain', '--use-inmemory-secretstorage',
    '--disable-updates', '--disable-telemetry', '--disable-workspace-trust', '--skip-welcome', '--skip-release-notes', '--new-window', ...argv,
  ];
  const run = start(VSCODE_BIN, all, isolated(path.join(dir, 'h'), path.join(dir, 't')), path.join(dir, 'log'));
  const page = await Page.open(port, Date.now() + 40_000);
  return { ...run, page };
}
/** An app's first start builds its caches. It is not measured: every run starts from a copy. */
async function warmUp() {
  fs.rmSync(OURS_TEMPLATE, { recursive: true, force: true });
  const ours = fresh('notvscode-first');
  await notvscode('one-file', SCENARIOS['one-file'], ours);
  fs.cpSync(ours, OURS_TEMPLATE, { recursive: true, filter: (f) => !/\/(log(\.samples)?|report\.json|phases)$/.test(f) });
  const dir = fresh('vscode-first');
  fs.mkdirSync(path.join(dir, 'u/User/globalStorage'), { recursive: true });
  fs.mkdirSync(path.join(dir, 'e'));
  fs.writeFileSync(path.join(dir, 'u/User/settings.json'), JSON.stringify(VSCODE_SETTINGS));
  const ui = { mode: 1, ...WINDOW };
  const state = { windowsState: { lastActiveWindow: { backupPath: '', uiState: ui }, openedWindows: [] } };
  fs.writeFileSync(path.join(dir, 'u/User/globalStorage/storage.json'), JSON.stringify(state));
  const { child, page } = await startVsCode(dir, [CODE]);
  await sleep(15_000);
  const size = await page.run('[innerWidth, innerHeight, devicePixelRatio, document.visibilityState]');
  console.log('VS Code window', JSON.stringify(size));
  child.kill('SIGTERM');
  await Promise.race([child.gone, sleep(8000)]);
  end(child);
  fs.rmSync(TEMPLATE, { recursive: true, force: true });
  fs.cpSync(dir, TEMPLATE, { recursive: true, filter: (f) => !/\.sock$|Singleton|\/log(\.samples)?$/.test(f) });
}
async function vscode(name, sc, dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.cpSync(TEMPLATE, dir, { recursive: true });
  const tabs = name === 'fifty-tabs' ? fs.readdirSync(sc.file).sort().map((f) => path.join(sc.file, f)) : null;
  const argv = tabs ?? (name === 'typing' ? ['--goto', `${sc.file}:6000:1`] : [sc.file]);
  const { child, at, samples, page } = await startVsCode(dir, argv);
  const within = (p, ms, what) => Promise.race([p, sleep(ms).then(() => Promise.reject(new Error(`${what}: no answer in ${ms / 1000} s`))), child.gone.then((c) => Promise.reject(new Error(`VS Code ended (${c})`)))]);
  try {
    const ready = async () => {
      while (!(await page.run("!!document.querySelector('.monaco-workbench')").catch(() => false))) await sleep(20);
      await page.run(fs.readFileSync(path.join(HERE, 'page.js'), 'utf8'));
    };
    await within(ready(), 40_000, 'the workbench');
    let text;
    if (tabs) {
      await within((async () => {
        while (!(await page.run("!!document.querySelector('.tab.active')"))) await sleep(50);
      })(), 30_000, 'the tabs');
      const active = () => page.run("document.querySelector('.tab.active').getAttribute('data-resource-name')");
      for (let i = 0; i < tabs.length; i++) {
        const name = await active();
        await within(page.run(`__bench.text(${JSON.stringify(name)})`), 20_000, name);
        if (i + 1 === tabs.length) break;
        await page.key(']', 'BracketRight', 221, 4 | 8); // Cmd+Shift+]: the next tab
        await within((async () => {
          while ((await active()) === name) await sleep(5);
        })(), 10_000, 'the next tab');
      }
    } else {
      text = await within(page.run(`__bench.text(${JSON.stringify(path.basename(sc.file))})`), 150_000, 'the text');
    }
    let result = {};
    if (sc.ours === 'scroll' || name === 'typing') {
      await sleep(3000);
      const idle = await page.run("(async () => { const t = []; for (let i = 0; i < 60; i++) t.push(await new Promise(requestAnimationFrame)); return { hz: 59000 / (t[59] - t[0]), seen: document.visibilityState }; })()");
      if (idle.seen !== 'visible' || idle.hz < 0.8 * HZ) throw new Error(`the window draws at ${Math.round(idle.hz)} Hz (${idle.seen})`);
    }
    if (sc.ours === 'scroll') {
      const r = await within(page.run(`__bench.scroll(${SCROLL_MS})`), 60_000, 'scrolling');
      await sleep(HOLD_SECS * 1000);
      result = {
        frames: r.intervals.n, late_frames: late(r.all), interval_p99_ms: r.intervals.p99, interval_max_ms: r.intervals.max,
        cpu_percent: cpuShare(readSamples(samples), r.from, r.to), rows_scrolled: r.rowsScrolled, row_height: r.rowHeight,
      };
    } else if (name === 'typing') {
      await page.run('__bench.watchKeys()');
      const before = Date.now();
      for (let i = 0; i < KEYS; i++) {
        const k = 'asdf'[i % 4];
        await page.key(k, `Key${k.toUpperCase()}`, k.toUpperCase().charCodeAt(0));
        const wait = before + ((i + 1) * 2000) / HZ - Date.now();
        if (wait > 0) await sleep(wait);
      }
      await sleep(1000);
      const keys = await page.run('__bench.keys()');
      const typed = await page.run("[...document.querySelectorAll('.editor-instance .view-line')].some((l) => l.textContent.includes('asdfasdfasdf'))");
      if (!typed || keys.n < 0.9 * KEYS) throw new Error(`typing was not seen (${keys.n} keys)`);
      await shot(page, dir);
      return { key_p50_ms: keys.p50, key_p99_ms: keys.p99, key_max_ms: keys.max };
    } else {
      await sleep(HOLD_SECS * 1000);
    }
    await shot(page, dir);
    const s = readSamples(samples);
    const memory = { settled_mb: settled(s, Date.now()), peak_mb: peak(s), processes: Math.max(...s.map((r) => r.processes)) };
    // VS Code shows a file when all of it is loaded.
    return { ...(text && sc.ours !== 'scroll' ? { text_ms: text - at, loaded_ms: text - at } : {}), ...result, ...memory };
  } finally {
    end(child);
  }
}
/** What the window showed, to look at afterwards. */
async function shot(page, dir) {
  const { data } = await page.send('Page.captureScreenshot', { format: 'png' });
  fs.writeFileSync(path.join(dir, 'window.png'), Buffer.from(data, 'base64'));
}

// ---- the runs ----------------------------------------------------------------------------------
/** Busy processor time of the whole Mac so far, in ms over all cores. */
function busyMs() {
  return os.cpus().reduce((a, c) => a + c.times.user + c.times.nice + c.times.sys, 0);
}
/** Other programs' share of one core: above this a run is not counted. */
const BUSY = 200;
const WAIT_MS = Number(args['wait-mins'] ?? 45) * 60_000;
/** Waits until nothing else has been busy for 12 s. The time waited is shared by all runs. */
let waited = 0;
async function quiet() {
  let calm = 0;
  while (calm < 4) {
    const [b, t] = [busyMs(), Date.now()];
    await sleep(3000);
    const ms = Date.now() - t;
    if ((100 * (busyMs() - b)) / ms < BUSY) calm++;
    else {
      waited += ms * (calm + 1);
      calm = 0;
    }
    if (waited > WAIT_MS) throw new Error('the Mac is busy with something else; run again with --resume');
  }
}
/** One run; done again when another program was busy meanwhile. */
async function undisturbed(app, name, measure) {
  for (;;) {
    await quiet();
    const dir = fresh(`${app}-${name}`);
    const [b, t] = [busyMs(), Date.now()];
    let r;
    try {
      r = await measure(name, SCENARIOS[name], dir);
    } catch (e) {
      r = { error: e.message };
    }
    const [busy, ms] = [busyMs() - b, Date.now() - t];
    const own = readSamples(path.join(dir, 'log.samples')).at(-1)?.cpu_ms ?? 0;
    r.others_percent = (100 * (busy - own)) / ms;
    if (r.others_percent < BUSY) return r;
    waited += ms;
    console.log(name, app, `not counted: other programs used ${Math.round(r.others_percent)}% of a core`);
  }
}
const results = {
  date: new Date().toISOString(),
  machine: `${execFileSync('/usr/sbin/sysctl', ['-n', 'machdep.cpu.brand_string'], { encoding: 'utf8' }).trim()}, ${os.totalmem() / 2 ** 30} GB, macOS ${execFileSync('/usr/bin/sw_vers', ['-productVersion'], { encoding: 'utf8' }).trim()}`,
  vscode: plist('CFBundleShortVersionString'),
  runs: {},
  medians: {},
};
const out = args.out ?? path.join(WORK, 'results.json');
fs.mkdirSync(path.dirname(out), { recursive: true });
if (args.resume !== undefined && fs.existsSync(out)) {
  const before = JSON.parse(fs.readFileSync(out, 'utf8'));
  if (before.vscode !== results.vscode || before.machine !== results.machine) throw new Error(`${out} is from something else`);
  results.runs = before.runs;
  for (const apps of Object.values(results.runs)) for (const app in apps) apps[app] = apps[app].filter((r) => !r.error);
  results.medians = before.medians;
}
await quiet();
await warmUp();
for (const name of only) {
  results.runs[name] ??= { notvscode: [], vscode: [] };
  for (let run = 0; run < RUNS; run++) {
    const apps = [['notvscode', notvscode], ['vscode', vscode]];
    // Each goes first as often as the other.
    for (const [app, measure] of run % 2 ? apps.reverse() : apps) {
      if (results.runs[name][app].length > run) continue;
      const r = await undisturbed(app, name, measure);
      results.runs[name][app].push(r);
      fs.writeFileSync(out, JSON.stringify(results, null, 2) + '\n');
      console.log(name, app, JSON.stringify(r, (_, v) => (typeof v === 'number' ? Math.round(v * 100) / 100 : v)));
      await sleep(1000);
    }
  }
  results.medians[name] = Object.fromEntries(
    Object.entries(results.runs[name]).map(([app, rs]) => {
      const good = rs.filter((r) => !r.error);
      const keys = Object.keys(good[0] ?? {});
      return [app, good.length ? { ok: good.length, ...Object.fromEntries(keys.map((k) => [k, median(good.map((r) => r[k]))])) } : { ok: 0, error: rs[0].error }];
    }),
  );
  fs.writeFileSync(out, JSON.stringify(results, null, 2) + '\n');
}
console.log(`written to ${out}`);
process.exit(0);
