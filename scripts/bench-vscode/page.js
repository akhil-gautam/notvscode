// Runs inside VS Code's window. Everything is measured where VS Code draws; nothing is patched.
(() => {
  const pct = (v, q) => v[Math.min(v.length - 1, Math.max(0, Math.ceil(q * v.length) - 1))];
  const stats = (all) => {
    const v = [...all].sort((a, b) => a - b);
    return { n: v.length, p50: pct(v, 0.5), p99: pct(v, 0.99), max: v[v.length - 1] };
  };
  const shown = () => document.querySelector('.editor-group-container.active .editor-instance .monaco-editor');
  const title = () => document.querySelector('.editor-group-container.active .tab.active')?.getAttribute('data-resource-name');
  const numbers = () =>
    [...(shown()?.querySelectorAll('.margin .line-numbers') ?? [])].map((e) => parseInt(e.textContent, 10)).filter(Number.isFinite);

  globalThis.__bench = {
    // The moment a file's text is on screen: its tab is the active one and its lines have words.
    text(name) {
      return new Promise((done) => {
        const look = () => {
          const lines = shown()?.querySelectorAll('.view-lines .view-line') ?? [];
          const words = [...lines].some((l) => l.textContent.trim().length > 3);
          if (title() === name && words) {
            const c = new MessageChannel();
            c.port1.onmessage = () => done(Date.now());
            c.port2.postMessage(0);
          } else requestAnimationFrame(look);
        };
        look();
      });
    },
    top: () => Math.min(...numbers()),
    rows: () => numbers().length,

    // Three rows a frame for `ms`, the same as notvscode's own measure does.
    async scroll(ms) {
      const target = shown().querySelector('.view-lines');
      const wheel = (deltaY) => target.dispatchEvent(new WheelEvent('wheel', { deltaY, wheelDeltaY: -deltaY, bubbles: true, cancelable: true }));
      const frame = () => new Promise((r) => requestAnimationFrame(r));
      // How far one unit of the wheel goes depends on VS Code's settings: measured, not assumed.
      const offset = () => {
        const line = shown().querySelector('.margin .line-numbers')?.parentElement;
        const n = parseInt(line.textContent, 10);
        return { n, y: line.getBoundingClientRect().top, h: line.getBoundingClientRect().height };
      };
      const a = offset();
      wheel(1200);
      for (let i = 0; i < 10; i++) await frame();
      const b = offset();
      const px = (b.n - a.n) * a.h - (b.y - a.y);
      if (!(px > 0)) throw new Error('the editor did not scroll');
      const unit = (1200 * 3 * a.h) / px;
      const first = this.top();
      const intervals = [];
      const from = Date.now();
      let last = 0;
      const t0 = performance.now();
      while (performance.now() - t0 < ms) {
        wheel(unit);
        const now = await frame();
        if (last) intervals.push(now - last);
        last = now;
      }
      const to = Date.now();
      for (let i = 0; i < 10; i++) await frame();
      return { from, to, intervals: stats(intervals), all: intervals, rowsScrolled: this.top() - first, pxPer1200: px, rowHeight: a.h };
    },

    // The main thread's work for one key: handling it, then drawing the frame that shows it. The
    // wait for the next display refresh is left out, as it is for notvscode, and so is the work
    // of VS Code's other threads and processes on that frame.
    watchKeys() {
      const samples = [];
      window.addEventListener(
        'keydown',
        () => {
          const s = { t0: performance.now() };
          const handled = new MessageChannel();
          handled.port1.onmessage = () => (s.handled ??= performance.now());
          handled.port2.postMessage(0);
          requestAnimationFrame(() => {
            s.frame = performance.now();
            const drawn = new MessageChannel();
            drawn.port1.onmessage = () => {
              const end = performance.now();
              const handling = s.handled !== undefined && s.handled <= s.frame ? s.handled : undefined;
              samples.push(handling === undefined ? end - s.t0 : handling - s.t0 + (end - s.frame));
            };
            drawn.port2.postMessage(0);
          });
        },
        { capture: true },
      );
      this.keys = () => stats(samples);
    },
  };
  return true;
})();
