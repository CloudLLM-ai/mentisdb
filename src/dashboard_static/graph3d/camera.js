// Orbit camera of the 3D memory view. No WebGL and no DOM.
//
// The chain can be 50,000 thoughts long and only some 30 lanes deep, so zooming
// out would leave a one-pixel line. Past `reach` the camera therefore stays put
// and the X axis is compressed instead: the lanes keep their size on screen
// and the chain turns into a dense timeline.

export const FOV = 36;
const MIN_ZOOM = 5;
const MIN_PITCH = 0.05, MAX_PITCH = 1.5;
/** Straight down, short of the vertical where the camera would lose its up direction. */
const ABOVE_PITCH = 1.555;
const HALF_TAN = Math.tan((FOV * Math.PI) / 360);

const clamp = (v, low, high) => Math.min(high, Math.max(low, v));
const ease = t => (t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2);
const KEYS = ['x', 'y', 'z', 'zoom', 'yaw', 'pitch'];

export class OrbitCamera {
  constructor() {
    /** What the user steers toward; `now` follows it with a short lag. */
    this.goal = { x: 0, y: 2, z: 0, zoom: 60, yaw: -0.5, pitch: 0.48 };
    this.now = { ...this.goal };
    this.bounds = { x0: 0, x1: 1, z0: -10, z1: 10, maxZoom: 1000 };
    this.aspect = 1.6;
    /** Largest real distance: the lanes then fill about half the screen height. */
    this.reach = 150;
    this.flight = null;
    this.instant = false;
    /** Looking straight down: every view keeps that direction until `orbit` or `setAbove(false)`. */
    this.above = false;
    this.before = null;
    /** Shares of the screen height that bars cover at the top and the bottom. */
    this.inset = { top: 0, bottom: 0 };
  }

  /** Real distance to the target and the compression of X for a zoom value. */
  split(zoom) {
    return { distance: Math.min(zoom, this.reach), xScale: Math.min(1, this.reach / zoom) };
  }

  /** Width along X, in layout units, that the screen shows at the target. */
  visibleWidth(state = this.now) {
    return 2 * HALF_TAN * this.aspect * state.zoom;
  }

  /** Zoom at which `width` layout units and the lanes fill the screen. */
  zoomFor(width) {
    const depth = this.bounds.z1 - this.bounds.z0;
    return clamp(Math.max(width / (2 * HALF_TAN * this.aspect), depth * 0.9), MIN_ZOOM, this.bounds.maxZoom);
  }

  /** Zoom at which `width` still fits at the front lane, which is nearer and so shows less. */
  zoomToFit(width, pitch) {
    const zoom = this.zoomFor(width);
    return zoom / (1 - Math.min(0.5, ((this.bounds.z1 + 2) * Math.cos(pitch)) / Math.min(zoom, this.reach)));
  }

  setBounds(x1, depth) {
    Object.assign(this.bounds, { x0: 0, x1, z0: -depth / 2, z1: depth / 2, maxZoom: 1e9 });
    this.reach = this.reachGoal();
    this.bounds.maxZoom = Math.max(this.zoomFor(x1 * 2 + 30), 90, this.lanesReach());
  }

  /** Distance from which all lanes fit between the bars, seen from above. */
  lanesReach() {
    const { z0, z1 } = this.bounds, clear = Math.max(0.4, 1 - this.inset.top - this.inset.bottom);
    return Math.max(60, (z1 - z0 + 6) / (2 * HALF_TAN * clear));
  }

  reachGoal() {
    return this.above ? this.lanesReach() : clamp((this.bounds.z1 - this.bounds.z0) * 1.8, 60, 150);
  }

  /** All lanes from above, in the middle of the space between the bars. */
  lanesView(zoom = this.now.zoom) {
    const reach = this.lanesReach();
    return { y: 2, z: (this.inset.bottom - this.inset.top) * HALF_TAN * reach, zoom: Math.max(zoom, reach) };
  }

  constrain(state) {
    const b = this.bounds;
    state.zoom = clamp(state.zoom, MIN_ZOOM, b.maxZoom);
    state.pitch = this.above ? ABOVE_PITCH : clamp(state.pitch, MIN_PITCH, MAX_PITCH);
    if (this.above) state.yaw = 0;
    state.x = clamp(state.x, b.x0 - 4, b.x1 + 4);
    state.z = clamp(state.z, b.z0 - 6, b.z1 + 6);
    state.y = clamp(state.y, -30, 16);
    return state;
  }

  jump(view) {
    this.flight = null;
    this.reach = this.reachGoal();
    this.constrain(Object.assign(this.goal, view));
    Object.assign(this.now, this.goal);
  }

  /** Glide to a view; long trips rise on the way so the route stays readable. */
  flyTo(view, seconds = 0) {
    const to = this.constrain({ ...this.now, ...view });
    // Turn the short way round.
    to.yaw = this.now.yaw + Math.atan2(Math.sin(to.yaw - this.now.yaw), Math.cos(to.yaw - this.now.yaw));
    if (this.instant) { this.jump(to); return; }
    const from = { ...this.now };
    const wide = this.visibleWidth({ zoom: Math.max(from.zoom, to.zoom) });
    const trip = Math.abs(to.x - from.x) / wide;
    const duration = seconds || clamp(0.7 + 0.28 * Math.log2(1 + trip * 2), 0.7, 2);
    this.flight = { from, to, duration, at: 0, rise: Math.min(1.8, 0.75 * Math.log2(1 + Math.max(0, trip - 0.4))) };
    Object.assign(this.goal, to);
  }

  /**
   * Look straight down with every lane on screen, or go back to the direction
   * from before. Returns the view to fly to.
   */
  setAbove(on) {
    const { now } = this;
    // Whole turns would otherwise be unwound on the way.
    now.yaw = Math.atan2(Math.sin(now.yaw), Math.cos(now.yaw));
    if (on && !this.above) this.before = { yaw: now.yaw, pitch: Math.min(this.goal.pitch, 0.9) };
    this.above = on;
    return on ? this.lanesView() : { ...this.before };
  }

  /** Stop a flight where it is, so the user's hand always wins. */
  grab() {
    if (this.flight) { this.flight = null; Object.assign(this.goal, this.now); }
  }

  /** Turn around the target; this also ends the view from above. */
  orbit(dx, dy) {
    this.grab();
    this.above = false;
    this.goal.yaw -= dx * 0.0052;
    this.goal.pitch += dy * 0.0046;
    this.constrain(this.goal);
  }

  /** Move the target with the pointer: `dx`, `dy` in pixels of a view `height` high. */
  pan(dx, dy, height) {
    this.grab();
    const { goal, now } = this, { distance, xScale } = this.split(now.zoom);
    const unit = (2 * HALF_TAN * distance) / height;
    const cos = Math.cos(now.yaw), sin = Math.sin(now.yaw);
    const right = -dx * unit, ahead = (dy * unit) / Math.max(0.35, Math.sin(now.pitch));
    goal.x += (right * cos - ahead * sin) / xScale;
    goal.z += -right * sin - ahead * cos;
    this.constrain(goal);
  }

  /** Zoom by `factor`, keeping layout position `x` (under the pointer) in place, and from above `z` too. */
  zoomBy(factor, x = this.goal.x, z = this.goal.z) {
    this.grab();
    const before = this.goal.zoom;
    this.goal.zoom *= factor;
    this.constrain(this.goal);
    this.goal.x = x + (this.goal.x - x) * (this.goal.zoom / before);
    if (this.above) this.goal.z = z + (this.goal.z - z) * (this.split(this.goal.zoom).distance / this.split(before).distance);
    this.constrain(this.goal);
  }

  /** Advance by `dt` seconds; true while anything still moves. */
  update(dt) {
    const { now, goal } = this;
    // The two directions have their own reach; change over without a jump.
    const more = this.reachGoal() - this.reach, turning = Math.abs(more) > 0.01;
    this.reach = turning && !this.instant ? this.reach + more * (1 - Math.exp(-dt * 7)) : this.reachGoal();
    if (this.flight) {
      const f = this.flight;
      f.at = Math.min(1, f.at + dt / f.duration);
      const t = ease(f.at);
      for (const key of KEYS) now[key] = f.from[key] + (f.to[key] - f.from[key]) * t;
      const log = Math.log(f.from.zoom) * (1 - t) + Math.log(f.to.zoom) * t;
      now.zoom = Math.min(Math.exp(log + f.rise * Math.sin(Math.PI * t) ** 2), Math.max(this.bounds.maxZoom, f.to.zoom));
      if (f.at === 1) { this.flight = null; Object.assign(now, f.to); }
      return true;
    }
    const k = this.instant ? 1 : 1 - Math.exp(-dt * 13);
    let moving = turning;
    for (const key of KEYS) {
      const delta = goal[key] - now[key];
      const small = key === 'x' ? now.zoom * 2e-5 : key === 'zoom' ? now.zoom * 1e-4 : 1e-4;
      if (Math.abs(delta) > small) { now[key] += delta * k; moving = true; } else now[key] = goal[key];
    }
    return moving;
  }

  /** Camera position relative to the target, in world units. */
  offset(state = this.now) {
    const { distance } = this.split(state.zoom);
    const flat = Math.cos(state.pitch) * distance;
    return [Math.sin(state.yaw) * flat, Math.sin(state.pitch) * distance, Math.cos(state.yaw) * flat];
  }
}
