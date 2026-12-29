// The 3D memory view: loads a chain, wires the scene to pointer, keyboard and
// panels, and draws only when something changes.
//
// Everything that comes from a chain (content, labels, agent names, chain keys)
// is untrusted and reaches the page through textContent only.
import { OrbitCamera } from './camera.js';
import {
  END, FLAG_BROKEN_LINK, FLAG_INVALIDATED, STEP, ancestry, buildModel, histogram, indexAtX, kindInfo,
  layoutModel, linksAt, planWindow, tickStep,
} from './model.js';
import { MemoryScene } from './scene.js';

/** Most thoughts held at once; longer chains are shown one range at a time. */
const MAX_LOADED = 50000;
const MAX_HITS = 200;
/** Seconds without input before the ambient motion stops altogether. */
const SLEEP_AFTER = 45;
const AMBIENT_FPS = 30;
/** Drawn pixels per CSS pixel while the CRT is on. */
const RETRO_RATIO = 0.5;

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (key === 'text') node.textContent = value;
    else if (key === 'class') node.className = value;
    else if (key === 'color') node.style.setProperty('--c', value);
    else if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
    else node.setAttribute(key, value === true ? '' : value);
  }
  node.append(...children.filter(c => c != null));
  return node;
}

const number = n => n.toLocaleString('en-US');
const two = n => String(n).padStart(2, '0');
function dateTime(ms) {
  const d = new Date(ms);
  return Number.isNaN(d.getTime()) ? '—' : `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`;
}

export function hasWebGL2() {
  try {
    const gl = document.createElement('canvas').getContext('webgl2');
    gl?.getExtension('WEBGL_lose_context')?.loseContext();
    return !!gl;
  } catch {
    return false;
  }
}

/**
 * Show `chainKey` in `root`. `api(path)` fetches JSON, `openThought(thought)`
 * opens the dashboard's thought dialog, `isBlocked()` says that a dialog has
 * the keyboard, `onSelect(id | null)` follows the selection.
 * Returns `{ select(id), dispose() }` and the view itself, for debugging.
 */
export function mount(root, options) {
  const view = new GraphView(root, options);
  view.start();
  return {
    select: id => view.selectId(id),
    dispose: () => view.dispose(),
    view,
  };
}

class GraphView {
  constructor(root, options) {
    Object.assign(this, options);
    this.root = root;
    this.stop = new AbortController();
    this.orbit = new OrbitCamera();
    const motion = matchMedia('(prefers-reduced-motion: reduce)');
    // The dashboard's CRT and Motion switches are data attributes of <html>.
    const display = () => {
      const { crt, motion: wanted } = document.documentElement.dataset;
      this.reduced = this.orbit.instant = motion.matches || wanted === 'off';
      this.retro = crt !== 'off';
    };
    display();
    const changed = () => { display(); this.resize(); };
    motion.addEventListener('change', changed, { signal: this.stop.signal });
    const switches = new MutationObserver(changed);
    switches.observe(document.documentElement, { attributes: true, attributeFilter: ['data-crt', 'data-motion'] });
    this.stop.signal.addEventListener('abort', () => switches.disconnect());
    this.hidden = { types: new Set(), kinds: new Set(), agents: new Set() };
    this.selected = null;
    this.walk = null;
    this.maxDepth = Infinity;
    this.hits = null;
    this.mode = 'order';
    this.pointer = null;
    this.hover = null;
    this.time = 0;
    this.lastInput = performance.now();
    this.frames = [];
    this.quality = 1;
    this.lastMove = 0;
    this.loadSeq = 0;
    this.panelSeq = 0;
    this.buildDom();
  }

  // ── Page ─────────────────────────────────────────────────────────────────

  buildDom() {
    const button = (text, title, onclick, extra = {}) => el('button', { type: 'button', class: 'g3d-btn', title, 'aria-label': title, text, onclick, ...extra });
    this.dom = {};
    const d = this.dom;
    d.canvas = el('canvas', { class: 'g3d-canvas', 'aria-hidden': 'true' });
    d.labels = el('div', { class: 'g3d-labels', 'aria-hidden': 'true' });
    d.tip = el('div', { class: 'g3d-tip', hidden: true });
    d.count = el('span', { class: 'g3d-count' });
    d.search = el('input', { type: 'search', class: 'g3d-search', placeholder: 'Search this chain', 'aria-label': 'Search this chain', autocomplete: 'off', spellcheck: 'false' });
    d.hits = el('span', { class: 'g3d-hits', 'aria-live': 'polite' });
    d.previous = button('‹', 'Previous match', () => this.cycleHit(-1), { hidden: true });
    d.next = button('›', 'Next match', () => this.cycleHit(1), { hidden: true });
    d.filter = button('Filter', 'Choose types, relations and agents', () => this.togglePopover('filters'), { 'aria-expanded': 'false' });
    d.order = button('Order', 'Even spacing by chain order (T)', () => this.setMode('order'), { 'aria-pressed': 'true' });
    d.clock = button('Time', 'Spacing by time, long pauses compressed (T)', () => this.setMode('time'), { 'aria-pressed': 'false' });
    d.above = button('Above', 'Look straight down; dragging then moves along the chain (V)', () => this.setAbove(!this.orbit.above), { 'aria-pressed': 'false' });
    d.help = button('?', 'Keyboard and mouse help', () => this.togglePopover('help'), { 'aria-expanded': 'false' });
    d.bar = el('div', { class: 'g3d-bar' },
      el('a', { class: 'g3d-btn', href: `#chains/${encodeURIComponent(this.chainKey)}`, title: 'Back to the thought list', text: '← List' }),
      el('span', { class: 'g3d-title', title: this.chainKey, text: this.chainKey }), d.count,
      el('span', { class: 'g3d-space' }),
      el('div', { class: 'g3d-searchbox', role: 'search' }, d.search, d.hits, d.previous, d.next),
      d.filter, el('div', { class: 'g3d-segment', role: 'group', 'aria-label': 'Spacing' }, d.order, d.clock),
      d.above, button('Fit', 'Show the whole chain (F)', () => this.fit()), d.help);
    d.filters = el('div', { class: 'g3d-popover g3d-filters', hidden: true, role: 'dialog', 'aria-label': 'Filters' });
    d.helpBox = el('div', { class: 'g3d-popover g3d-help', hidden: true, role: 'dialog', 'aria-label': 'Help' }, ...this.helpRows());
    d.panel = el('aside', { class: 'g3d-panel', hidden: true, 'aria-label': 'Selected thought' });
    d.history = el('canvas', { class: 'g3d-history' });
    d.marks = el('canvas', { class: 'g3d-history' });
    d.window = el('div', { class: 'g3d-window' });
    d.track = el('div', { class: 'g3d-track', tabindex: '0', role: 'slider', 'aria-label': 'Position in the chain', 'aria-valuemin': '0' }, d.history, d.marks, d.window);
    d.older = button('Older', 'Load the older range of this chain', () => this.shiftRange(-1), { hidden: true });
    d.newer = button('Newer', 'Load the newer range of this chain', () => this.shiftRange(1), { hidden: true });
    d.timeline = el('div', { class: 'g3d-timeline' }, d.older, button('Genesis', 'Go to the first thought (Home)', () => this.goEnd(-1)), d.track,
      button('Head', 'Go to the newest thought (End)', () => this.goEnd(1)), d.newer);
    d.status = el('div', { class: 'g3d-status', role: 'status' });
    d.live = el('div', { class: 'g3d-live', 'aria-live': 'polite' });
    d.stage = el('div', {
      class: 'g3d-stage', tabindex: '0', role: 'application',
      'aria-label': `3D view of chain ${this.chainKey}. Left and right arrows walk the chain, Enter opens a thought, question mark lists all keys.`,
    }, d.canvas, d.labels);
    d.shell = el('div', { class: 'g3d g3d-off' }, d.stage, d.bar, d.filters, d.helpBox, d.panel, d.timeline, d.tip, d.status, d.live);
    this.root.replaceChildren(d.shell);
  }

  helpRows() {
    const row = (keys, what) => el('div', { class: 'g3d-key' }, el('kbd', { text: keys }), el('span', { text: what }));
    return [
      el('h3', { text: 'Reading the scene' }),
      el('p', { text: 'Left to right is chain order, oldest to newest. Each lane in depth is one thought type. Height is importance. The chain through the blocks is the hash chain; arcs are references and relations, and light runs along them toward the older thought. Hatched, empty blocks were superseded.' }),
      el('h3', { text: 'Mouse and touch' }),
      row('Drag', 'orbit; from above, move'), row('Right or Shift drag', 'move (two fingers on touch); from above, orbit'), row('Wheel, pinch', 'zoom at the pointer'),
      row('Sideways wheel', 'travel along the chain'), row('Click', 'select and trace its links back'), row('Double click', 'fly close'),
      el('h3', { text: 'Keyboard' }),
      row('← →', 'previous, next thought'), row('↑ ↓', 'follow a link back, forward'), row('Shift + arrows', 'orbit'), row('A D W S', 'move'),
      row('+ −', 'zoom'), row('Home End', 'genesis, head'), row('F', 'whole chain'), row('V', 'from above, and back'), row('T', 'order or time spacing'),
      row('[ ]', 'fewer, more ancestry steps'), row('Enter', 'open the thought'), row('/', 'search'), row('Esc', 'clear'),
    ];
  }

  status(message, ...actions) {
    this.dom.status.replaceChildren(...(message ? [el('div', { class: 'g3d-card' }, el('p', { text: message }), ...actions)] : []));
  }

  listLink() {
    return el('a', { class: 'g3d-btn', href: `#chains/${encodeURIComponent(this.chainKey)}`, text: 'Open the thought list' });
  }

  // ── Start, load, leave ───────────────────────────────────────────────────

  async start() {
    if (!hasWebGL2()) {
      this.status('This view needs WebGL 2, which this browser does not offer or has turned off. The list shows the same thoughts.', this.listLink());
      return;
    }
    try {
      this.scene = new MemoryScene(this.dom.canvas);
    } catch (error) {
      this.status(`The 3D view could not start: ${error.message}`, this.listLink());
      return;
    }
    this.watchContext();
    this.listen();
    this.resize();
    await this.load(this.thoughtId ?? null);
  }

  graph(query) {
    return this.api(`/dashboard/api/chains/${encodeURIComponent(this.chainKey)}/graph?${new URLSearchParams(query)}`);
  }

  /** Load the range around thought `id`, around index `center`, or at the head. */
  async load(id = null, center = null) {
    const seq = ++this.loadSeq;
    const gone = () => seq !== this.loadSeq || this.stop.signal.aborted;
    this.status('Loading thoughts…');
    try {
      let notice = null;
      if (id && center === null) {
        try {
          center = (await this.api(`/dashboard/api/thoughts/${encodeURIComponent(this.chainKey)}/${encodeURIComponent(id)}`)).index;
        } catch {
          notice = 'That thought is not in this chain.';
          id = null;
        }
      }
      const head = await this.graph({ limit: 1 });
      if (gone()) return;
      if (!head.total) { this.status('This chain has no thoughts yet.', this.listLink()); return; }
      const plan = planWindow(head.total, MAX_LOADED, head.max_limit, center ?? undefined);
      const pages = new Array(plan.length);
      let next = 0, loaded = 0;
      const worker = async () => {
        while (next < plan.length && !gone()) {
          const at = next++;
          pages[at] = await this.graph(plan[at]);
          loaded += pages[at].count;
          if (!gone() && plan.length > 1) this.status(`Loading thoughts… ${number(loaded)} of ${number(Math.min(MAX_LOADED, head.total))}`);
        }
      };
      await Promise.all([worker(), worker(), worker()]);
      if (gone()) return;
      this.show(buildModel(pages), id, center);
      this.status(notice);
      if (notice) setTimeout(() => { if (!gone()) this.status(null); }, 4000);
    } catch (error) {
      if (!gone()) this.status(`Could not load the chain: ${error.message}`, this.listLink());
    }
  }

  show(model, id, center) {
    this.model = model;
    this.layout = layoutModel(model);
    if (this.morph) this.scene.u.uMix.value = this.morph.to;
    this.morph = null;
    this.selected = null;
    this.walk = null;
    this.hits = null;
    this.hover = null;
    this.scene.setModel(model, this.layout);
    this.dom.shell.classList.remove('g3d-off');
    this.dom.panel.hidden = true;
    const { from, count, total } = model;
    this.dom.count.textContent = count === total ? `${number(total)} thought${total === 1 ? '' : 's'}` : `${number(from)}–${number(from + count - 1)} of ${number(total)}`;
    this.dom.older.hidden = from === 0;
    this.dom.newer.hidden = from + count >= total;
    this.dom.track.setAttribute('aria-valuemin', from);
    this.dom.track.setAttribute('aria-valuemax', from + count - 1);
    this.buildFilters();
    this.applyBounds();
    this.applyState();
    this.drawHistory();
    const local = id ? model.idToLocal.get(id) : undefined;
    if (local !== undefined) {
      this.orbit.jump({ ...this.homeView(), x: this.scene.layoutX(local) });
      this.select(local, { fly: true });
    } else {
      this.orbit.jump(center === null ? this.homeView() : { ...this.homeView(), x: this.scene.layoutX(Math.max(0, Math.min(count - 1, center - from))) });
      if (!this.reduced) {
        // A short arrival: settle from a little farther out.
        const home = { ...this.orbit.now };
        this.orbit.jump({ zoom: home.zoom * 1.35, yaw: home.yaw + 0.22, pitch: home.pitch + 0.14 });
        this.orbit.flyTo(home, 1.5);
      }
    }
    this.wake();
  }

  applyBounds() {
    const last = this.model.count - 1, { bar, timeline, stage } = this.dom, h = stage.clientHeight || 1;
    this.orbit.inset = { top: (bar.offsetTop + bar.offsetHeight) / h, bottom: (h - timeline.offsetTop) / h };
    this.orbit.setBounds(this.scene.layoutX(last), this.layout.depth);
  }

  /** The opening view: the newest part of the chain, or all of a short one. */
  homeView() {
    const end = this.scene.layoutX(this.model.count - 1);
    const width = Math.min(end + 12, 170);
    const view = { x: end - width * 0.42 + 4, y: this.orbit.reach < 100 ? 5 : 2, z: this.layout.depth * 0.09, zoom: Math.max(26, this.orbit.zoomFor(width) * 0.8), yaw: -0.3, pitch: 0.5 };
    return this.orbit.above ? { ...view, ...this.orbit.lanesView(view.zoom) } : view;
  }

  /**
   * Fly to what `target` returns. While the spacing still changes between order
   * and time it holds the camera, so a flight asked for then starts after it.
   */
  fly(target) {
    if (this.morph) this.morph.then = target;
    else this.orbit.flyTo(target());
    this.wake();
  }

  fit() {
    this.fly(() => {
      const end = this.scene.layoutX(this.model.count - 1), pitch = 0.62;
      const width = end * 1.06 + 12, zoom = this.orbit.above ? this.orbit.zoomFor(width) : this.orbit.zoomToFit(width, pitch);
      return { x: end / 2, y: 2, z: 0, yaw: 0, pitch, ...(this.orbit.above ? this.orbit.lanesView(zoom) : { zoom }) };
    });
  }

  /** Look straight down on the chain, or return to the direction from before. */
  setAbove(on) {
    if (!this.model || on === this.orbit.above) return;
    const view = this.orbit.setAbove(on);
    this.showAbove();
    this.fly(() => view);
    this.input();
  }

  /** Orbiting leaves the view from above, so the button follows the camera. */
  turn(dx, dy) {
    this.orbit.orbit(dx, dy);
    this.showAbove();
  }

  showAbove() { this.dom.above.setAttribute('aria-pressed', this.orbit.above); }

  goEnd(side) {
    const { from, count, total } = this.model;
    if (side < 0 && from > 0) { this.load(null, 0); return; }
    if (side > 0 && from + count < total) { this.load(null, total - 1); return; }
    this.fly(() => {
      const x = this.scene.layoutX(side < 0 ? 0 : count - 1), zoom = Math.min(this.orbit.now.zoom, 90);
      return { x: x - side * this.orbit.visibleWidth({ zoom }) * 0.28, zoom };
    });
  }

  shiftRange(side) {
    const { from, count } = this.model;
    this.load(null, Math.round(from + count / 2 + side * count * 0.9));
  }

  dispose() {
    this.stop.abort();
    this.loadSeq++;
    cancelAnimationFrame(this.request);
    clearTimeout(this.timer);
    this.request = this.timer = 0;
    this.scene?.dispose();
    this.scene = null;
    this.root.replaceChildren();
  }

  // ── Input ────────────────────────────────────────────────────────────────

  listen() {
    const { stage, track, search } = this.dom, { signal } = this.stop;
    const on = (target, type, fn, extra = {}) => target.addEventListener(type, fn, { signal, ...extra });
    new ResizeObserver((_, observer) => { if (signal.aborted) observer.disconnect(); else this.resize(); }).observe(stage);

    const touches = new Map();
    let drag = null, pinch = null;
    const local = e => { const r = stage.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    on(stage, 'pointerdown', e => {
      if (!this.model) return;
      stage.setPointerCapture(e.pointerId);
      touches.set(e.pointerId, local(e));
      const [x, y] = local(e);
      // From above, a plain drag moves the map and the other one orbits.
      const other = e.button === 2 || e.button === 1 || e.shiftKey;
      drag = { x, y, moved: 0, pan: other !== this.orbit.above, button: e.button };
      if (touches.size === 2) pinch = this.pinchOf(touches);
      this.closePopovers();
      this.input();
    });
    on(stage, 'pointermove', e => {
      if (!this.model) return;
      const [x, y] = local(e);
      this.pointer = { x, y, type: e.pointerType };
      if (!touches.has(e.pointerId)) { this.updateHover(); return; }
      touches.set(e.pointerId, [x, y]);
      if (touches.size >= 2 && pinch) {
        const now = this.pinchOf(touches);
        this.orbit.pan(now.x - pinch.x, now.y - pinch.y, this.scene.size.height);
        this.orbit.zoomBy(pinch.spread / Math.max(1, now.spread), ...this.anchor(now.x, now.y));
        pinch = now;
        drag.moved = 99;
      } else if (drag) {
        const dx = x - drag.x, dy = y - drag.y;
        drag.moved += Math.abs(dx) + Math.abs(dy);
        if (drag.moved > 5) {
          this.setHover(null);
          stage.classList.add('g3d-dragging');
          if (drag.pan) this.orbit.pan(dx, dy, this.scene.size.height); else this.turn(dx, dy);
        }
        drag.x = x; drag.y = y;
      }
      this.input();
    });
    const release = async e => {
      if (!touches.delete(e.pointerId)) return;
      if (touches.size) { pinch = null; const [first] = touches.values(); drag = { x: first[0], y: first[1], moved: 99 }; return; }
      stage.classList.remove('g3d-dragging');
      const click = e.type === 'pointerup' && drag && drag.moved <= 5 && drag.button === 0;
      drag = pinch = null;
      if (click) {
        const [x, y] = local(e);
        const found = await this.pickAt(x, y);
        if (!signal.aborted) this.activate(found);
      }
    };
    on(stage, 'pointerup', release);
    on(stage, 'pointercancel', release);
    on(stage, 'pointerleave', () => { this.pointer = null; this.setHover(null); });
    on(stage, 'contextmenu', e => e.preventDefault());
    on(stage, 'dblclick', () => {
      const i = this.selected;
      if (i !== null) this.fly(() => ({ ...this.focusOf(i), zoom: 20 }));
    });
    on(stage, 'wheel', e => {
      if (!this.model) return;
      e.preventDefault();
      const unit = e.deltaMode === 1 ? 18 : e.deltaMode === 2 ? 400 : 1;
      const dx = e.deltaX * unit, dy = e.deltaY * unit;
      if (Math.abs(dx) > Math.abs(dy) && !e.ctrlKey) {
        this.orbit.grab();
        this.orbit.goal.x += (dx / this.scene.size.width) * this.orbit.visibleWidth();
        this.orbit.constrain(this.orbit.goal);
      } else {
        const [x, y] = local(e);
        const factor = Math.exp(Math.max(-0.5, Math.min(0.5, dy * (e.ctrlKey ? 0.011 : 0.0019))));
        this.orbit.zoomBy(factor, ...this.anchor(x, y));
      }
      this.input();
    }, { passive: false });

    on(document, 'keydown', e => this.key(e));
    on(search, 'keydown', e => {
      if (e.key === 'Enter') { e.preventDefault(); if (this.hits && this.hits.text === search.value.trim()) this.cycleHit(e.shiftKey ? -1 : 1); else this.search(); }
      if (e.key === 'Escape') { search.value = ''; this.search(); stage.focus(); }
    });
    on(search, 'search', () => { if (!search.value) this.search(); });

    const seek = e => {
      const r = track.getBoundingClientRect();
      const x = ((e.clientX - r.left) / r.width) * this.scene.layoutX(this.model.count - 1);
      this.orbit.grab();
      this.orbit.goal.x = x;
      this.orbit.goal.zoom = Math.min(this.orbit.goal.zoom, this.orbit.zoomFor(Math.max(170, this.orbit.bounds.x1 * 0.4)));
      this.orbit.constrain(this.orbit.goal);
      this.input();
    };
    on(track, 'pointerdown', e => { if (this.model) { track.setPointerCapture(e.pointerId); seek(e); } });
    on(track, 'pointermove', e => { if (this.model && track.hasPointerCapture(e.pointerId)) seek(e); });

    on(document, 'visibilitychange', () => { if (!document.hidden) this.wake(); });
  }

  /** A lost context takes its buffers along; when the browser is ready again, start a new one. */
  watchContext() {
    const { canvas } = this.dom, { signal } = this.stop;
    canvas.addEventListener('webglcontextlost', e => {
      e.preventDefault();
      if (signal.aborted || canvas !== this.dom.canvas) return;
      this.lost = true;
      this.status('The graphics context was lost. Waiting for the browser to restore it…', this.listLink());
    }, { signal });
    canvas.addEventListener('webglcontextrestored', () => {
      if (signal.aborted || canvas !== this.dom.canvas) return;
      const mix = this.scene.u.uMix.value;
      this.scene.abandon();
      this.dom.canvas = el('canvas', { class: 'g3d-canvas', 'aria-hidden': 'true' });
      canvas.replaceWith(this.dom.canvas);
      this.scene = new MemoryScene(this.dom.canvas);
      this.scene.u.uMix.value = mix;
      this.watchContext();
      this.lost = false;
      this.status(null);
      if (this.model) { this.scene.setModel(this.model, this.layout); this.applyState(); }
      this.resize();
    }, { signal });
  }

  pinchOf(touches) {
    const [a, b] = touches.values();
    return { x: (a[0] + b[0]) / 2, y: (a[1] + b[1]) / 2, spread: Math.hypot(a[0] - b[0], a[1] - b[1]) };
  }

  /** Layout position under the pointer, X limited to what is reasonably near the target. */
  anchor(x, y) {
    const at = this.scene.layoutAt(x, y), { now } = this.orbit, reach = this.orbit.visibleWidth();
    return at === null ? [now.x, now.z] : [Math.max(now.x - reach, Math.min(now.x + reach, at[0])), at[1]];
  }

  key(e) {
    if (!this.model || e.ctrlKey || e.metaKey || e.altKey || this.isBlocked()) return;
    const target = e.target instanceof Element ? e.target : null;
    if (target?.closest('input, select, textarea')) return;
    const inTrack = target === this.dom.track;
    if (target?.closest('button, a') && ['Enter', ' '].includes(e.key)) return;
    if (target?.closest('.g3d-panel, .g3d-popover') && e.key.startsWith('Arrow')) return;
    const { orbit } = this;
    const arrow = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    const move = { a: [1, 0], d: [-1, 0], w: [0, 1], s: [0, -1] }[e.key.toLowerCase()];
    if (arrow && e.shiftKey) this.turn(arrow[0] * -46, arrow[1] * -40);
    else if (arrow && inTrack) { orbit.grab(); orbit.goal.x += (arrow[0] - arrow[1]) * orbit.visibleWidth() * 0.2; orbit.constrain(orbit.goal); }
    else if (arrow && arrow[0]) this.walkChain(arrow[0]);
    else if (arrow) this.walkLinks(arrow[1]);
    else if (move) orbit.pan(move[0] * 90, move[1] * 90, this.scene.size.height);
    else if (e.key === '+' || e.key === '=') orbit.zoomBy(0.75);
    else if (e.key === '-' || e.key === '_') orbit.zoomBy(1.33);
    else if (e.key === 'Home') this.goEnd(-1);
    else if (e.key === 'End') this.goEnd(1);
    else if (e.key === 'f' || e.key === 'F') this.fit();
    else if (e.key === 'v' || e.key === 'V') this.setAbove(!orbit.above);
    else if (e.key === 't' || e.key === 'T') this.setMode(this.mode === 'order' ? 'time' : 'order');
    else if (e.key === '[') this.stepDepth(-1);
    else if (e.key === ']') this.stepDepth(1);
    else if (e.key === '/') this.dom.search.focus();
    else if (e.key === '?') this.togglePopover('help');
    else if (e.key === 'Enter' && this.selected !== null) this.openSelected();
    else if (e.key === 'Escape') this.escape();
    else return;
    e.preventDefault();
    this.input();
  }

  escape() {
    if (!this.dom.filters.hidden || !this.dom.helpBox.hidden) this.closePopovers();
    else if (this.selected !== null) this.select(null);
    else if (this.hits) { this.dom.search.value = ''; this.search(); }
  }

  walkChain(step) {
    const from = this.selected ?? this.nearest();
    let i = this.selected === null ? from : from + step;
    while (i >= 0 && i < this.model.count && !this.visible[i]) i += step;
    if (i >= 0 && i < this.model.count) this.select(i, { fly: true, near: true });
  }

  /** Up follows the first link back, down goes to the first thought linking here. */
  walkLinks(direction) {
    if (this.selected === null) return;
    const { links, outgoing, incoming } = this.model;
    const side = direction < 0 ? outgoing : incoming, ends = direction < 0 ? links.target : links.source;
    for (const link of linksAt(side, this.selected)) {
      if (this.linkVisible[link] && ends[link] >= 0) { this.select(ends[link], { fly: true }); return; }
    }
  }

  input() { this.lastInput = performance.now(); this.wake(); }

  // ── Picking and hover ────────────────────────────────────────────────────

  async pickAt(x, y) {
    for (let tries = 0; tries < 30; tries++) {
      if (!this.scene) return null;
      const found = await this.scene.pick(x, y);
      if (found !== undefined) return found;
      await new Promise(resolve => setTimeout(resolve, 4));
    }
    return null;
  }

  async updateHover() {
    if (this.hovering || !this.pointer || this.pointer.type === 'touch' || !this.scene) return;
    this.hovering = true;
    const { pointer } = this;
    const found = await this.scene.pick(pointer.x, pointer.y);
    this.hovering = false;
    if (!this.scene || !this.pointer) return;
    if (found !== undefined && !this.dom.stage.classList.contains('g3d-dragging')) this.setHover(found);
    if (this.pointer !== pointer) this.updateHover();
  }

  setHover(found) {
    const key = found ? `${found.node ?? ''}/${found.link ?? ''}` : null;
    if (key !== this.hover) {
      this.hover = key;
      this.scene.u.uHover.value.set(found?.node ?? -1, found?.link ?? -1);
      this.dom.stage.classList.toggle('g3d-pointing', !!found);
      this.dom.tip.hidden = !found;
      if (found) this.dom.tip.replaceChildren(...(found.node !== undefined ? this.nodeTip(found.node) : this.linkTip(found.link)));
      this.lastInput = performance.now();
      this.wake();
    }
    if (found && this.pointer) {
      const { tip } = this.dom, { width, height } = this.scene.size;
      const w = tip.offsetWidth, h = tip.offsetHeight;
      const x = this.pointer.x + 16 + w > width ? this.pointer.x - w - 12 : this.pointer.x + 16;
      const y = Math.min(Math.max(8, this.pointer.y + 14), height - h - 8);
      tip.style.transform = `translate(${Math.round(x)}px, ${Math.round(y)}px)`;
    }
  }

  indexOf(i) { return `#${number(this.model.from + i)}`; }
  laneOf(i) { return this.layout.lanes[this.layout.lane[i]]; }

  nodeTip(i) {
    const { model } = this, lane = this.laneOf(i);
    const notes = [];
    if (model.flags[i] & FLAG_INVALIDATED) notes.push('superseded');
    if (model.flags[i] & FLAG_BROKEN_LINK) notes.push('hash link broken');
    return [
      el('div', { class: 'g3d-tip-head', color: lane.color }, el('b', { text: lane.type }), el('span', { text: this.indexOf(i) }), notes.length ? el('em', { text: notes.join(', ') }) : null),
      el('div', { class: 'g3d-tip-text', text: model.labels[i] || '(no text)' }),
      el('div', { class: 'g3d-tip-meta', text: `${model.agents[model.agent[i]]} · ${dateTime(model.time[i])}` }),
    ];
  }

  linkTip(l) {
    const { links, kinds } = this.model, info = kindInfo(kinds[links.kind[l]]);
    return [
      el('div', { class: 'g3d-tip-head', color: info.color }, el('span', { text: this.indexOf(links.source[l]) }), el('b', { text: info.label }), el('span', { text: this.targetName(l) })),
      el('div', { class: 'g3d-tip-meta', text: this.targetNote(l) }),
    ];
  }

  targetName(l) {
    const { links, externals } = this.model;
    if (links.target[l] >= 0) return this.indexOf(links.target[l]);
    const what = externals[links.external[l]];
    if (links.end[l] === END.FOREIGN) return `chain ${what.chain_key}`;
    return what.index != null ? `#${number(what.index)}` : `${what.thought_id.slice(0, 8)}…`;
  }

  targetNote(l) {
    const { links, labels } = this.model;
    const expired = links.active[l] ? '' : 'No longer in force. ';
    const where = {
      [END.LOADED]: labels[links.target[l]],
      [END.OUTSIDE]: 'Outside the loaded range.',
      [END.FOREIGN]: 'A thought in another chain.',
      [END.MISSING]: 'This chain has no such thought.',
    }[links.end[l]];
    return expired + where;
  }

  activate(found) {
    if (!found) { if (this.selected !== null) this.select(null); return; }
    if (found.node !== undefined) this.select(found.node, { fly: true, near: true });
    else {
      const { source, target } = this.model.links;
      this.select(target[found.link] >= 0 ? target[found.link] : source[found.link], { fly: true });
    }
  }

  // ── Selection, filters, search ───────────────────────────────────────────

  selectId(id) {
    if (!id) { this.select(null); return; }
    const local = this.model?.idToLocal.get(id);
    if (local !== undefined) this.select(local, { fly: true }); else this.load(id);
  }

  select(i, { fly = false, near = false } = {}) {
    if (i === this.selected && i !== null) { if (fly) this.fly(() => this.viewOfSelection(near)); return; }
    this.selected = i;
    this.maxDepth = Infinity;
    this.applyState();
    this.scene.u.uReveal.value = 0;
    this.onSelect(i === null ? null : this.model.ids[i]);
    if (i === null) {
      this.dom.panel.hidden = true;
      this.panelSeq++;
    } else {
      this.dom.live.textContent = `${this.laneOf(i).type} ${this.indexOf(i)}: ${this.model.labels[i]}`;
      if (fly) this.fly(() => this.viewOfSelection(near));
      this.renderPanel();
    }
    this.drawMarks();
    this.wake();
  }

  focusOf(i) {
    return { x: this.scene.layoutX(i), y: Math.min(9, this.layout.y[i]), z: this.layout.z[i] };
  }

  /** Frame the thought with the first steps of its ancestry, clear of the panel. */
  viewOfSelection(near) {
    if (this.selected === null) return {}; // cleared before the flight began
    const i = this.selected, at = this.focusOf(i), { now } = this.orbit;
    let left = at.x;
    for (const step of this.walk.steps.slice(1, 4)) for (const j of step) left = Math.min(left, this.scene.layoutX(j));
    const span = at.x - left;
    // Keep the user's zoom when it already suits; never pull back over a long trail.
    const wanted = this.orbit.zoomFor(Math.min(190, Math.max(34, span * 1.7 + 14))) * 0.8;
    const keep = near && this.orbit.above && now.zoom <= this.orbit.reach;
    const zoom = keep ? now.zoom : near && now.zoom < 120 ? Math.min(now.zoom, Math.max(wanted, 30)) : Math.max(30, wanted);
    const width = this.orbit.visibleWidth({ zoom });
    const beside = this.scene.size.width > 760, panel = beside ? 0.14 : 0;
    // The panel is at the side, or below on a narrow screen.
    const drop = beside ? 0 : this.orbit.split(zoom).distance * 0.13;
    const back = Math.min(span * 0.5, width * 0.26);
    if (this.orbit.above) {
      // Like a map: move across the lanes only as far as the thought needs.
      const room = beside ? (width / this.orbit.aspect) * this.orbit.split(zoom).xScale * 0.28 : 0;
      const z = Math.max(at.z + drop - room, Math.min(at.z + drop + room, now.z));
      return { x: at.x - back + width * panel, y: 2, z, zoom };
    }
    return { x: at.x - back + width * panel * Math.cos(now.yaw), y: at.y * 0.6 - drop, z: at.z * 0.55, zoom, pitch: Math.min(Math.max(now.pitch, 0.3), 0.85) };
  }

  stepDepth(change) {
    if (this.selected === null) return;
    const full = ancestry(this.model, this.selected, this.linkVisible).steps.length - 1;
    const next = Math.max(0, Math.min(full, Math.min(this.maxDepth, full) + change));
    this.maxDepth = next === full ? Infinity : next;
    this.applyState();
    this.scene.u.uReveal.value = Math.min(this.scene.u.uReveal.value, next);
    this.renderAncestry();
    this.drawMarks();
    this.wake();
  }

  /** Recompute what is visible, lit and matched, and upload it. */
  applyState() {
    const { model, hidden } = this, { links } = model;
    const types = model.types.map(t => !hidden.types.has(t)), agents = model.agents.map(a => !hidden.agents.has(a));
    const kinds = model.kinds.map(k => !hidden.kinds.has(k));
    const visible = new Uint8Array(model.count), linkVisible = new Uint8Array(links.count);
    for (let i = 0; i < model.count; i++) visible[i] = types[model.type[i]] && agents[model.agent[i]] ? 1 : 0;
    for (let l = 0; l < links.count; l++) {
      const t = links.target[l];
      linkVisible[l] = kinds[links.kind[l]] && visible[links.source[l]] && (t < 0 || visible[t]) ? 1 : 0;
    }
    this.visible = visible;
    this.linkVisible = linkVisible;
    this.walk = this.selected === null ? null : ancestry(model, this.selected, linkVisible, this.maxDepth);
    let spineDepth = null;
    if (this.walk) {
      // The hash links into and out of the selected thought stay lit.
      spineDepth = new Int16Array(model.count).fill(-1);
      spineDepth[this.selected] = 0;
      if (this.selected + 1 < model.count) spineDepth[this.selected + 1] = 0;
    }
    this.scene.setState({ depth: this.walk?.depth, linkDepth: this.walk?.linkDepth, visible, linkVisible, match: this.hits?.match ?? null, spineDepth });
  }

  async search() {
    const text = this.dom.search.value.trim();
    const seq = this.searchSeq = (this.searchSeq ?? 0) + 1;
    if (!text) { this.setHits(null); return; }
    this.dom.hits.textContent = '…';
    try {
      const query = new URLSearchParams({ text, per_page: MAX_HITS });
      const data = await this.api(`/dashboard/api/chains/${encodeURIComponent(this.chainKey)}/search?${query}`);
      if (seq !== this.searchSeq || !this.model || this.stop.signal.aborted) return;
      const found = (data.thoughts ?? []).map(t => this.model.idToLocal.get(t.id ?? t.thought_id));
      const list = found.filter(i => i !== undefined);
      const match = new Uint8Array(this.model.count);
      for (const i of list) match[i] = 1;
      this.setHits({ text, list, match, at: -1, outside: found.length - list.length });
      if (list.length) this.cycleHit(1);
    } catch (error) {
      if (seq === this.searchSeq) { this.setHits(null); this.dom.hits.textContent = 'failed'; this.dom.hits.title = error.message; }
    }
  }

  setHits(hits) {
    this.hits = hits;
    const { hits: label, previous, next } = this.dom;
    previous.hidden = next.hidden = !hits?.list.length;
    label.title = hits?.outside ? `${hits.outside} more outside the loaded range` : '';
    label.textContent = !hits ? '' : hits.list.length ? `${hits.list.length}` : 'none';
    if (this.model) { this.applyState(); this.drawMarks(); }
    this.wake();
  }

  cycleHit(step) {
    const { hits } = this;
    if (!hits?.list.length) return;
    hits.at = (hits.at + step + hits.list.length) % hits.list.length;
    this.dom.hits.textContent = `${hits.at + 1}/${hits.list.length}`;
    // Show where the match sits without starting a trace over the others.
    if (this.selected !== null) this.select(null);
    const i = hits.list[hits.at];
    this.fly(() => ({ ...this.focusOf(i), z: this.orbit.above ? this.layout.z[i] : this.layout.z[i] * 0.5, zoom: Math.min(this.orbit.now.zoom, 70) }));
    this.scene.u.uHover.value.set(i, -1);
    this.dom.live.textContent = `Match ${hits.at + 1}: ${this.model.labels[i]}`;
    this.callout = i;
    this.input();
  }

  setMode(mode) {
    if (mode === this.mode || !this.model) return;
    this.mode = mode;
    this.dom.order.setAttribute('aria-pressed', mode === 'order');
    this.dom.clock.setAttribute('aria-pressed', mode === 'time');
    this.orbit.grab();
    const pin = this.selected ?? this.nearest();
    this.morph = { to: mode === 'time' ? 1 : 0, pin, offset: this.orbit.now.x - this.scene.layoutX(pin) };
    this.wake();
  }

  closePopovers() {
    for (const [box, button] of [['filters', 'filter'], ['helpBox', 'help']]) {
      this.dom[box].hidden = true;
      this.dom[button].setAttribute('aria-expanded', 'false');
    }
  }

  togglePopover(name) {
    const box = name === 'filters' ? this.dom.filters : this.dom.helpBox, open = box.hidden;
    this.closePopovers();
    box.hidden = !open;
    this.dom[name === 'filters' ? 'filter' : 'help'].setAttribute('aria-expanded', open);
  }

  buildFilters() {
    const { model, layout, hidden } = this;
    const changed = () => {
      const any = hidden.types.size + hidden.kinds.size + hidden.agents.size;
      this.dom.filter.classList.toggle('g3d-on', any > 0);
      this.dom.filter.textContent = any ? `Filter · ${any} off` : 'Filter';
      this.applyState();
      if (this.selected !== null) this.renderPanel();
      this.wake();
    };
    const boxes = [];
    const check = (set, value, label, count, color, line) => {
      const input = el('input', { type: 'checkbox', checked: !set.has(value) });
      input.addEventListener('change', () => { if (input.checked) set.delete(value); else set.add(value); changed(); });
      boxes.push({ input, set, value });
      return el('label', { class: 'g3d-check', color }, input, el('i', { class: line ? 'g3d-line' : 'g3d-dot' }), el('span', { text: label, title: label }), el('small', { text: number(count) }));
    };
    const section = (title, set, values, ...rows) => {
      const all = on => { for (const v of values) if (on) set.delete(v); else set.add(v); for (const b of boxes) if (b.set === set) b.input.checked = !set.has(b.value); changed(); };
      return el('section', {}, el('header', {}, el('h3', { text: title }),
        el('button', { type: 'button', text: 'All', onclick: () => all(true) }), el('button', { type: 'button', text: 'None', onclick: () => all(false) })), ...rows);
    };
    const kindCount = new Uint32Array(model.kinds.length), agentCount = new Uint32Array(model.agents.length);
    for (const k of model.links.kind) kindCount[k]++;
    for (const a of model.agent) agentCount[a]++;
    const families = [...new Set(layout.lanes.map(l => l.family))].reverse();
    const byCount = counts => (a, b) => counts[b] - counts[a];
    this.dom.filters.replaceChildren(
      section('Thought types', hidden.types, model.types, ...families.map(f => el('div', { class: 'g3d-family' }, el('h4', { text: f.label, color: f.color }),
        ...layout.lanes.filter(l => l.family === f).map(l => check(hidden.types, l.type, l.type, l.count, l.color))))),
      section('Relations', hidden.kinds, model.kinds, ...(model.kinds.length ? model.kinds.map((_, i) => i).sort(byCount(kindCount)).map(i => check(hidden.kinds, model.kinds[i], kindInfo(model.kinds[i]).label, kindCount[i], kindInfo(model.kinds[i]).color, true))
        : [el('p', { text: 'No links in this range.' })])),
      section('Agents', hidden.agents, model.agents, el('div', { class: 'g3d-scroll' }, ...model.agents.map((_, i) => i).sort(byCount(agentCount)).map(i => check(hidden.agents, model.agents[i], model.agents[i], agentCount[i], '#8b949e')))),
    );
  }

  // ── Side panel ───────────────────────────────────────────────────────────

  async renderPanel() {
    const i = this.selected, { model } = this, lane = this.laneOf(i), seq = ++this.panelSeq;
    const field = (name, ...value) => [el('dt', { text: name }), el('dd', {}, ...value)];
    const content = el('div', { class: 'g3d-content', text: model.labels[i] });
    const extra = el('dl', { class: 'g3d-fields' });
    const importance = model.importance[i];
    const notes = [];
    if (model.flags[i] & FLAG_INVALIDATED) {
      const by = [...linksAt(model.incoming, i)].filter(l => kindInfo(model.kinds[model.links.kind[l]]).strong);
      notes.push(el('p', { class: 'g3d-note' }, by.length ? 'Replaced by ' : 'Superseded by a later thought outside this range.', ...by.map(l => this.jumpButton(model.links.source[l]))));
    }
    if (model.flags[i] & FLAG_BROKEN_LINK) notes.push(el('p', { class: 'g3d-note g3d-bad', text: 'Its prev_hash does not match the thought before it: the hash chain is broken here.' }));
    this.dom.trail = el('section', {});
    const list = (title, side, name) => {
      const ls = [...linksAt(side, i)];
      if (!ls.length) return null;
      return el('section', {}, el('h4', { text: `${title} (${ls.length})` }), el('ul', { class: 'g3d-links' }, ...ls.slice(0, 40).map(l => this.linkRow(l, name))));
    };
    const open = el('button', { type: 'button', class: 'g3d-btn g3d-primary', text: 'Open full detail', onclick: () => this.openSelected() });
    this.dom.panel.replaceChildren(
      el('header', { color: lane.color }, el('span', { class: 'g3d-badge', text: lane.type }), el('span', { class: 'g3d-index', text: this.indexOf(i) }),
        el('button', { type: 'button', class: 'g3d-btn g3d-close', 'aria-label': 'Close', title: 'Close (Esc)', text: '×', onclick: () => this.select(null) })),
      el('div', { class: 'g3d-body' }, ...notes, content,
        el('dl', { class: 'g3d-fields' }, ...field('Agent', model.agents[model.agent[i]]), ...field('Time', dateTime(model.time[i])),
          ...field('Importance', el('meter', { min: 0, max: 1, value: importance }), ` ${importance.toFixed(2)}`)),
        extra, list('Links back to', model.outgoing, 'target'), list('Linked from', model.incoming, 'source'), this.dom.trail),
      el('footer', {}, open),
    );
    this.renderAncestry();
    this.dom.panel.hidden = false;
    this.thought = null;
    try {
      const thought = await this.api(`/dashboard/api/thoughts/${encodeURIComponent(this.chainKey)}/${encodeURIComponent(model.ids[i])}`);
      if (seq !== this.panelSeq) return;
      this.thought = thought;
      content.textContent = thought.content || '(no text)';
      const tags = [...(thought.tags ?? []), ...(thought.concepts ?? [])];
      extra.append(...(thought.role ? field('Role', thought.role) : []),
        ...(tags.length ? field('Tags', ...tags.map(t => el('span', { class: 'g3d-tag', text: t }))) : []),
        ...field('Hash', el('code', { text: `${thought.hash.slice(0, 16)}…`, title: thought.hash })),
        ...field('Previous', el('code', { text: thought.prev_hash ? `${thought.prev_hash.slice(0, 16)}…` : 'genesis', title: thought.prev_hash })));
    } catch (error) {
      if (seq === this.panelSeq) content.append(el('p', { class: 'g3d-note', text: `The full text could not be loaded: ${error.message}` }));
    }
  }

  jumpButton(i) {
    return el('button', { type: 'button', class: 'g3d-jump', color: this.laneOf(i).color, title: this.model.labels[i], text: this.indexOf(i), onclick: () => this.select(i, { fly: true }) });
  }

  linkRow(l, side) {
    const { links, kinds, externals, labels } = this.model, info = kindInfo(kinds[links.kind[l]]);
    const other = links[side][l];
    const kind = el('span', { class: 'g3d-kind', color: info.color, text: info.label });
    if (other >= 0) return el('li', {}, kind, this.jumpButton(other), el('span', { class: 'g3d-rest', text: labels[other] }));
    const what = externals[links.external[l]];
    let go = el('span', { class: 'g3d-target', text: this.targetName(l) });
    if (links.end[l] === END.OUTSIDE) go = el('button', { type: 'button', class: 'g3d-jump', text: this.targetName(l), title: 'Load that range', onclick: () => this.load(null, what.index) });
    if (links.end[l] === END.FOREIGN) go = el('a', { class: 'g3d-jump', href: `#graph/${encodeURIComponent(what.chain_key)}/${encodeURIComponent(what.thought_id)}`, text: this.targetName(l), title: 'Open that chain in 3D' });
    return el('li', {}, kind, go, el('span', { class: 'g3d-rest', text: this.targetNote(l) }));
  }

  renderAncestry() {
    const { steps } = this.walk, box = this.dom.trail;
    const full = this.maxDepth === Infinity ? steps.length - 1 : ancestry(this.model, this.selected, this.linkVisible).steps.length - 1;
    if (!full) { box.replaceChildren(el('h4', { text: 'Ancestry' }), el('p', { class: 'g3d-rest', text: 'No links to loaded thoughts.' })); return; }
    const shown = steps.length - 1;
    const step = (text, title, change, off) => el('button', { type: 'button', class: 'g3d-btn', text, title, 'aria-label': title, disabled: off, onclick: () => this.stepDepth(change) });
    box.replaceChildren(
      el('header', {}, el('h4', { text: 'Ancestry' }), step('−', 'Fewer steps ([)', -1, shown === 0), el('span', { text: `${shown} of ${full} step${full === 1 ? '' : 's'}` }), step('+', 'More steps (])', 1, shown === full)),
      el('ol', { class: 'g3d-steps' }, ...steps.slice(1, 13).map(list => el('li', {}, ...list.slice(0, 8).map(i => this.jumpButton(i)), list.length > 8 ? el('span', { class: 'g3d-rest', text: `and ${number(list.length - 8)} more` }) : null))),
      steps.length > 13 ? el('p', { class: 'g3d-rest', text: `and ${steps.length - 13} more steps` }) : '',
    );
  }

  async openSelected() {
    const id = this.model.ids[this.selected];
    try {
      const thought = this.thought?.id === id ? this.thought : await this.api(`/dashboard/api/thoughts/${encodeURIComponent(this.chainKey)}/${encodeURIComponent(id)}`);
      if (!this.stop.signal.aborted) this.openThought(thought);
    } catch { /* the panel already says why */ }
  }

  // ── Timeline ─────────────────────────────────────────────────────────────

  drawable(canvas) {
    const ratio = Math.min(2, devicePixelRatio || 1), { clientWidth: w, clientHeight: h } = this.dom.track;
    canvas.width = Math.max(1, Math.round(w * ratio));
    canvas.height = Math.max(1, Math.round(h * ratio));
    const context = canvas.getContext('2d');
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    return { context, w, h };
  }

  drawHistory() {
    if (!this.model) return;
    const { context, w, h } = this.drawable(this.dom.history), { lanes, lane } = this.layout;
    // The scene from above: one row per lane, brighter where thoughts are dense.
    const rows = lanes.length, bins = Math.max(1, Math.min(Math.floor(w / 1.5), this.model.count));
    const counts = histogram(this.mode === 'time' ? this.layout.time : this.layout.order, lane, rows, bins);
    const most = Math.max(1, counts.reduce((a, b) => Math.max(a, b), 0));
    const step = w / bins, row = (h - 8) / rows, tall = Math.max(1.5, row - 0.5), wide = Math.max(1.5, Math.min(step, 5));
    for (let l = 0; l < rows; l++) {
      context.fillStyle = lanes[l].color;
      for (let b = 0; b < bins; b++) {
        const n = counts[b * rows + l];
        if (!n) continue;
        context.globalAlpha = 0.35 + 0.65 * Math.sqrt(n / most);
        context.fillRect(b * step, 4 + l * row, wide, tall);
      }
    }
    context.globalAlpha = 1;
    this.drawMarks();
  }

  /** Selection, its ancestry and search hits on the timeline. */
  drawMarks() {
    const { context, w, h } = this.drawable(this.dom.marks), xs = this.mode === 'time' ? this.layout.time : this.layout.order;
    const at = i => (xs[i] / (xs[xs.length - 1] || 1)) * (w - 2);
    if (this.hits && !this.walk) { context.fillStyle = '#f0f4ff'; for (const i of this.hits.list) context.fillRect(at(i), 0, 1.5, 6); }
    if (this.walk) {
      context.fillStyle = 'rgba(6,10,32,0.66)';
      context.fillRect(0, 0, w, h);
      for (const step of this.walk.steps.slice(1)) for (const i of step) { context.fillStyle = this.laneOf(i).color; context.fillRect(at(i), 4, 2, h - 8); }
      context.fillStyle = '#ffffff';
      context.fillRect(at(this.selected) - 0.5, 0, 3, h);
    }
  }

  // ── Frames ───────────────────────────────────────────────────────────────

  resize() {
    if (!this.scene) return;
    const { clientWidth: w, clientHeight: h } = this.dom.stage;
    if (!w || !h) return;
    this.trackWidth = 0;
    // With the CRT on, one drawn pixel covers a block of 2 by 2 on the page.
    this.scene.resize(w, h, this.retro ? RETRO_RATIO : Math.min(devicePixelRatio || 1, 2) * this.quality, this.retro);
    this.dom.canvas.classList.toggle('g3d-pixels', this.retro);
    this.orbit.aspect = w / h;
    if (this.model) { this.applyBounds(); this.drawHistory(); }
    this.dirty = true;
    this.wake();
  }

  nearest() {
    const { now } = this.orbit, m = this.scene.u.uMix.value, { order, time } = this.layout;
    if (m === 0) return Math.max(0, Math.min(order.length - 1, Math.round(now.x / STEP)));
    if (m === 1) return indexAtX(time, now.x);
    return this.morph?.pin ?? 0;
  }

  wake() {
    this.dirty = true;
    if (this.request || !this.scene || this.stop.signal.aborted) return;
    clearTimeout(this.timer);
    this.timer = 0;
    this.last = performance.now();
    this.request = requestAnimationFrame(t => this.frame(t));
  }

  frame(now) {
    this.request = 0;
    if (!this.scene || !this.model || this.lost) return;
    const dt = Math.min(0.1, Math.max(0, (now - this.last) / 1000));
    this.last = now;
    const { u } = this.scene;
    if (this.morph) this.advanceMorph(dt);
    const moving = this.orbit.update(dt) || !!this.morph;
    let animating = false;
    const approach = (uniform, goal, rate) => {
      const delta = goal - uniform.value;
      if (Math.abs(delta) < 0.004 || this.reduced) uniform.value = goal; else { uniform.value += delta * (1 - Math.exp(-dt * rate)); animating = true; }
    };
    approach(u.uSelected, this.walk ? 1 : 0, 9);
    approach(u.uSearch, this.hits?.list.length ? 1 : 0, 9);
    // Light the ancestry step by step; deep trails speed up to stay under three seconds.
    const last = this.walk ? this.walk.steps.length + 4 : 0;
    if (this.walk && u.uReveal.value < last) {
      u.uReveal.value = this.reduced ? last : Math.min(last, u.uReveal.value + dt * Math.max(3.4, last / 2.8));
      animating = true;
    }
    if (!this.reduced) this.time += dt;
    u.uTime.value = this.time % 3600;

    this.scene.aim(this.orbit, this.nearest());
    this.scene.render();
    this.placeLabels();
    this.placeWindow();
    if (moving && this.pointer) this.updateHover();
    const busy = moving || animating || this.dirty;
    this.dirty = false;
    this.measure(dt, moving);

    if (moving || animating) this.request = requestAnimationFrame(t => this.frame(t));
    else if (busy) this.wakeLater(0);
    else if (!this.reduced && now - this.lastInput < SLEEP_AFTER * 1000) this.wakeLater(1000 / AMBIENT_FPS - 6);
  }

  /** Slow ambient frames between inputs; any input replaces them with full speed. */
  wakeLater(ms) {
    if (this.reduced && ms === 0) return;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => {
      this.timer = 0;
      if (!this.request && this.scene) this.request = requestAnimationFrame(t => this.frame(t));
    }, ms);
  }

  advanceMorph(dt) {
    const { u } = this.scene, { to, pin, offset } = this.morph;
    const at = this.reduced ? 1 : Math.min(1, (this.morph.at ?? 0) + dt / 0.9);
    this.morph.at = at;
    const t = at * at * (3 - 2 * at);
    u.uMix.value = at === 1 ? to : to ? t : 1 - t;
    this.applyBounds();
    const x = this.scene.layoutX(pin) + offset;
    this.orbit.goal.x = this.orbit.now.x = x;
    if (at === 1) {
      const { then } = this.morph;
      this.morph = null;
      this.drawHistory();
      if (then) this.fly(then);
    }
  }

  /**
   * Draw at a lower resolution while motion stays slow (the median of a second,
   * so a single hitch does not count) and at the full one again at rest.
   */
  measure(dt, moving) {
    if (!moving) {
      this.frames.length = 0;
      if (this.quality < 1 && performance.now() - this.lastMove > 700) { this.quality = 1; this.resize(); }
      return;
    }
    this.lastMove = performance.now();
    this.frames.push(dt);
    if (this.frames.length < 60) return;
    const median = this.frames.sort((a, b) => a - b)[30];
    this.frames.length = 0;
    if (median > 0.024 && this.quality > 0.5) { this.quality *= 0.75; this.resize(); }
  }

  placeWindow() {
    const end = this.scene.layoutX(this.model.count - 1) || 1, { now } = this.orbit;
    const half = this.orbit.visibleWidth() / 2, a = Math.max(0, (now.x - half) / end), b = Math.min(1, (now.x + half) / end);
    const { track, window: box } = this.dom, width = this.trackWidth ||= track.clientWidth;
    const w = Math.max(6, (b - a) * width);
    box.style.width = `${w}px`;
    box.style.transform = `translateX(${Math.min(width - w, a * width)}px)`;
    const value = this.model.from + this.nearest();
    if (value !== this.shownValue) {
      this.shownValue = value;
      track.setAttribute('aria-valuenow', value);
      track.setAttribute('aria-valuetext', `Thought ${value}`);
    }
  }

  label(n, kind) {
    this.pool ??= [];
    while (this.pool.length <= n) { const node = el('div', {}); this.dom.labels.append(node); this.pool.push(node); }
    const node = this.pool[n];
    if (node.className !== kind) node.className = kind;
    return node;
  }

  put(n, kind, text, color, x, y) {
    const node = this.label(n, kind);
    if (node.textContent !== text) node.textContent = text;
    if (node.dataset.color !== color) { node.dataset.color = color; node.style.setProperty('--c', color); }
    node.style.transform = `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px)`;
    node.hidden = false;
  }

  placeLabels() {
    const { scene, layout, model } = this, { width, height } = scene.size;
    let n = 0;
    // Lane names stick to the left edge of the screen, or to the start of the chain.
    const v = scene.camera.position.clone(), m = scene.matrix.elements;
    const start = scene.u.uChain.value.x - 3, end = scene.u.uChain.value.y;
    const spots = [];
    for (const lane of layout.lanes) {
      const kx = m[8] * lane.z + m[12], kw = m[11] * lane.z + m[15], edge = (20 / width) * 2 - 1;
      let x = (edge * kw - kx) / (m[0] - edge * m[3]);
      if (!Number.isFinite(x) || m[3] * x + kw <= 0) x = start;
      const p = scene.project(v.set(Math.min(end, Math.max(start, x)), 0, lane.z));
      // At the start of the chain the names stand to its left, clear of the blocks.
      if (p) spots.push({ lane, x: Math.max(16, x < start ? p.x - 6 : p.x), y: p.y, before: x < start && p.x > 150 });
    }
    spots.sort((a, b) => a.y - b.y);
    const gaps = spots.slice(1).map((s, i) => s.y - spots[i].y);
    const tight = gaps.length && gaps.reduce((a, b) => a + b, 0) / gaps.length < 12.5;
    let lastY = -99;
    const put = (text, color, x, y, kind, before) => {
      if (y < 62 || y > height - 106 || x > width - 40 || y - lastY < 12) return;
      lastY = y;
      this.put(n++, before ? `${kind} g3d-before` : kind, text, color, x, y);
    };
    if (tight) {
      for (const family of new Set(spots.map(s => s.lane.family))) {
        const own = spots.filter(s => s.lane.family === family), mid = own[Math.floor(own.length / 2)];
        put(family.label, family.color, mid.x, own.reduce((a, s) => a + s.y, 0) / own.length, 'g3d-lane g3d-familyname', mid.before);
      }
    } else for (const s of spots) put(s.lane.type.replace(/([a-z])([A-Z])/g, '$1 $2'), s.lane.color, s.x, s.y, 'g3d-lane', s.before);

    // Index and date ticks along the front edge.
    const { now } = this.orbit, span = this.orbit.visibleWidth(), front = layout.depth / 2 + 2.6;
    const xs = this.mode === 'time' ? layout.time : layout.order;
    if (!this.morph) {
      const step = tickStep(span / STEP, 9);
      const first = indexAtX(xs, now.x - span), last = indexAtX(xs, now.x + span);
      let lastX = -999;
      const tick = i => {
        // On the front edge, or as low as the timeline allows when that is off screen.
        const { x } = scene.localOf(i, v), low = 1 - ((height - 92) / height) * 2;
        const at = (low * (m[3] * x + m[15]) - m[1] * x - m[13]) / (m[9] - low * m[11]);
        const p = scene.project(v.set(x, 0, Number.isFinite(at) ? Math.min(front, at) : front));
        if (!p || p.x < lastX + 112 || p.x > width - 54 || p.y > height - 84 || p.y < 70) return;
        lastX = p.x;
        const day = dateTime(model.time[i]);
        this.put(n++, 'g3d-tick', `${this.indexOf(i)}  ${span / STEP < 60 ? day.slice(5) : day.slice(0, 10)}`, '#c9d3f5', p.x, p.y);
      };
      if (this.mode === 'order') {
        const offset = (step - (model.from % step)) % step;
        for (let i = offset + Math.max(0, Math.ceil((first - offset) / step)) * step; i <= last; i += step) tick(i);
      } else for (let x = Math.max(0, now.x - span); x <= now.x + span; x += span / 9) { const i = indexAtX(xs, x); if (Math.abs(xs[i] - x) < span / 9) tick(i); }
    }

    // The arrow points at the selected thought.
    if (this.selected != null) {
      const p = scene.project(scene.localOf(this.selected, v)), edge = scene.project(scene.localOf(this.selected, v).setY(layout.y[this.selected] + scene.half[this.selected]));
      if (p && edge && p.y > 60 && p.y < height - 90) this.put(n++, 'g3d-arrow', '', '#ffffff', p.x - Math.max(4, Math.hypot(p.x - edge.x, p.y - edge.y)), p.y);
    }

    // The match a search is standing on.
    if (this.hits && this.callout != null && !this.walk) {
      const p = scene.project(scene.localOf(this.callout, v).setY(layout.y[this.callout] + 1.2));
      if (p) this.put(n++, 'g3d-callout', model.labels[this.callout], this.laneOf(this.callout).color, p.x, p.y);
    }
    for (let i = n; i < (this.pool?.length ?? 0); i++) this.pool[i].hidden = true;
  }
}
