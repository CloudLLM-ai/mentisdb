// WebGL side of the 3D memory view: buffers, passes, bloom and GPU picking.
import * as THREE from './vendor/three.module.min.js';
import * as GLSL from './shaders.js';
import { FOV } from './camera.js';
import { FLAG_BROKEN_LINK, FLAG_INVALIDATED, STEP, kindInfo, tickStep } from './model.js';

/** Instances per draw call; whole chunks outside the view are skipped. */
const CHUNK = 2048;
const BLOOM_LEVELS = 5;
/** Side, in device pixels, of the square around the pointer that is picked. */
const PICK_SIZE = 9;
const LINK_BIT = 1 << 30;

/** Colors go to the shaders in linear light. */
function linear(hex) {
  const c = new THREE.Color(hex);
  return [c.r, c.g, c.b];
}

function geometry(positions, index = null, normals = null) {
  const g = new THREE.InstancedBufferGeometry();
  g.setAttribute('position', new THREE.BufferAttribute(new Float32Array(positions), 3));
  if (normals) g.setAttribute('normal', new THREE.BufferAttribute(new Float32Array(normals), 3));
  if (index) g.setIndex(index);
  return g;
}

function boxGeometry() {
  const box = new THREE.BoxGeometry(1, 1, 1);
  const g = geometry(box.attributes.position.array, Array.from(box.index.array), box.attributes.normal.array);
  box.dispose();
  return g;
}

/** A strip along X = 0..1 with Y = -1 and 1 on its two sides. */
function stripGeometry(segments) {
  const positions = [], index = [];
  for (let i = 0; i <= segments; i++) {
    positions.push(i / segments, -1, 0, i / segments, 1, 0);
    if (i) { const k = i * 2; index.push(k - 2, k - 1, k, k - 1, k + 1, k); }
  }
  return geometry(positions, index);
}

function quads(depths) {
  const positions = [], index = [];
  depths.forEach((z, i) => {
    positions.push(-1, -1, z, 1, -1, z, 1, 1, z, -1, 1, z);
    index.push(i * 4, i * 4 + 1, i * 4 + 2, i * 4, i * 4 + 2, i * 4 + 3);
  });
  return geometry(positions, index);
}

export class MemoryScene {
  constructor(canvas) {
    this.canvas = canvas;
    this.renderer = new THREE.WebGLRenderer({
      canvas, antialias: false, alpha: false, stencil: false, depth: false, powerPreference: 'high-performance',
    });
    this.renderer.autoClear = false;
    this.renderer.info.autoReset = false;
    this.camera = new THREE.PerspectiveCamera(FOV, 1, 0.1, 1000);
    this.scene = new THREE.Scene();
    this.pickScene = new THREE.Scene();
    this.frustum = new THREE.Frustum();
    this.matrix = new THREE.Matrix4();
    this.box = new THREE.Box3();
    this.chunks = [];
    this.disposables = [];
    this.size = { width: 1, height: 1, ratio: 1 };
    this.origin = { index: 0, x: 0 };
    this.pixels = new Uint8Array(PICK_SIZE * PICK_SIZE * 4);
    this.picking = false;
    this.disposed = false;
    this.u = {
      uOrigin: { value: new THREE.Vector2() }, uMix: { value: 0 }, uXs: { value: 1 }, uPx: { value: 1 },
      uPixelRatio: { value: 1 }, uTime: { value: 0 }, uSelected: { value: 0 }, uReveal: { value: 0 }, uSearch: { value: 0 },
      uHover: { value: new THREE.Vector2(-1, -1) }, uFog: { value: new THREE.Vector2(100, 400) },
      uDensity: { value: 1 }, uCrowd: { value: 1 }, uChain: { value: new THREE.Vector2() }, uRange: { value: 500 },
      uRetro: { value: 0 }, uScreen: { value: new THREE.Vector2(1, 1) },
      uCenter: { value: new THREE.Vector3() }, uGrid: { value: new THREE.Vector4(STEP * 10, 0, 5, 1) },
    };
    this.buildMaterials();
    this.buildBackdrop();
    this.buildPost();
  }

  material(vertexShader, fragmentShader, options = {}) {
    const m = new THREE.ShaderMaterial({ vertexShader, fragmentShader, glslVersion: THREE.GLSL3, ...options });
    // One uniform table for every material: set once per frame.
    m.uniforms = options.uniforms ?? this.u;
    this.disposables.push(m);
    return m;
  }

  buildMaterials() {
    const light = {
      transparent: true, depthWrite: false, side: THREE.DoubleSide, blending: THREE.CustomBlending,
      blendSrc: THREE.OneFactor, blendDst: THREE.OneMinusSrcAlphaFactor,
    };
    const pick = { blending: THREE.NoBlending, side: THREE.DoubleSide, defines: { PICK: 1 } };
    this.materials = {
      block: this.material(GLSL.BLOCK_VERTEX, GLSL.BLOCK_FRAGMENT),
      stem: this.material(GLSL.STEM_VERTEX, GLSL.STEM_FRAGMENT, light),
      spine: this.material(GLSL.SPINE_VERTEX, GLSL.SPINE_FRAGMENT, light),
      arc: this.material(GLSL.ARC_VERTEX, GLSL.ARC_FRAGMENT, light),
      marker: this.material(GLSL.MARKER_VERTEX, GLSL.MARKER_FRAGMENT, light),
      lane: this.material(GLSL.LANE_VERTEX, GLSL.LANE_FRAGMENT, light),
      floor: this.material(GLSL.FLOOR_VERTEX, GLSL.FLOOR_FRAGMENT, light),
      sky: this.material(GLSL.SKY_VERTEX, GLSL.SKY_FRAGMENT, { depthTest: false, depthWrite: false }),
      pickBlock: this.material(GLSL.BLOCK_VERTEX, GLSL.PICK_OUT, pick),
      pickArc: this.material(GLSL.ARC_VERTEX, GLSL.PICK_OUT, pick),
      pickMarker: this.material(GLSL.MARKER_VERTEX, GLSL.PICK_OUT, pick),
    };
  }

  add(scene, geometry, material, order) {
    const mesh = new THREE.Mesh(geometry, material);
    mesh.frustumCulled = false;
    mesh.matrixAutoUpdate = false;
    mesh.renderOrder = order;
    scene.add(mesh);
    return mesh;
  }

  buildBackdrop() {
    this.screen = new THREE.BufferGeometry();
    this.screen.setAttribute('position', new THREE.BufferAttribute(new Float32Array([-1, -1, 0, 3, -1, 0, -1, 3, 0]), 3));
    this.plane = quads([0]);
    this.plane.instanceCount = 1;
    this.disposables.push(this.screen, this.plane);
    this.add(this.scene, this.screen, this.materials.sky, -10);
    this.add(this.scene, this.plane, this.materials.floor, 1);
  }

  buildPost() {
    const half = this.renderer.extensions.has('EXT_color_buffer_float') || this.renderer.extensions.has('EXT_color_buffer_half_float');
    const type = half ? THREE.HalfFloatType : THREE.UnsignedByteType;
    const target = (options = {}) => {
      const t = new THREE.WebGLRenderTarget(4, 4, { type, depthBuffer: false, ...options });
      this.disposables.push(t);
      return t;
    };
    this.main = target({ depthBuffer: true, samples: 4 });
    this.down = Array.from({ length: BLOOM_LEVELS }, () => target());
    this.pickTarget = target({ type: THREE.UnsignedByteType, depthBuffer: true, minFilter: THREE.NearestFilter, magFilter: THREE.NearestFilter });
    this.pickTarget.setSize(PICK_SIZE, PICK_SIZE);
    const off = { depthTest: false, depthWrite: false };
    const source = () => ({ uSource: { value: null }, uTexel: { value: new THREE.Vector2() } });
    this.post = {
      down: this.material(GLSL.SCREEN_VERTEX, GLSL.DOWN_FRAGMENT, { ...off, uniforms: { ...source(), uFirst: { value: 0 } } }),
      up: this.material(GLSL.SCREEN_VERTEX, GLSL.UP_FRAGMENT, {
        ...off, transparent: true, blending: THREE.CustomBlending, blendSrc: THREE.OneFactor, blendDst: THREE.OneFactor,
        uniforms: { ...source(), uGain: { value: 1 } },
      }),
      out: this.material(GLSL.SCREEN_VERTEX, GLSL.OUTPUT_FRAGMENT, {
        ...off, uniforms: { uSource: { value: null }, uBloom: { value: null }, uGlow: { value: 0.42 }, uRetro: this.u.uRetro },
      }),
    };
    this.postScene = new THREE.Scene();
    this.postMesh = this.add(this.postScene, this.screen, this.post.out, 0);
    this.flat = new THREE.Camera();
  }

  /** `retro` snaps corners to whole pixels and draws in dithered 15-bit color. */
  resize(width, height, ratio, retro = false) {
    this.size = { width, height, ratio };
    this.u.uRetro.value = retro ? 1 : 0;
    // Lines keep most of a pixel at low resolution, or they would break up.
    this.u.uPixelRatio.value = Math.max(ratio, 0.8);
    this.renderer.setPixelRatio(ratio);
    this.renderer.setSize(width, height, false);
    const w = Math.max(1, Math.floor(width * ratio)), h = Math.max(1, Math.floor(height * ratio));
    this.main.setSize(w, h);
    this.u.uScreen.value.set(w, h);
    this.down.forEach((t, i) => t.setSize(Math.max(1, w >> (i + 1)), Math.max(1, h >> (i + 1))));
    this.camera.aspect = width / height;
  }

  // ── Data ─────────────────────────────────────────────────────────────────

  /** Upload a model. Column arrays are kept, so state changes are cheap. */
  setModel(model, layout) {
    this.clearModel();
    this.model = model;
    this.layout = layout;
    const { count, links } = model;
    const colors = layout.lanes.map(l => linear(l.color));
    const block = { x: new Float32Array(count * 2), place: new Float32Array(count * 4), color: new Float32Array(count * 3), state: new Float32Array(count * 4) };
    const spine = { x: new Float32Array(count * 4), place: new Float32Array(count * 4), a: new Float32Array(count * 3), b: new Float32Array(count * 3), state: new Float32Array(count * 4) };
    this.half = new Float32Array(count);
    for (let i = 0; i < count; i++) {
      const size = 1.45 + 0.5 * model.importance[i], color = colors[layout.lane[i]];
      this.half[i] = size / 2;
      block.x.set([layout.order[i], layout.time[i]], i * 2);
      block.place.set([layout.y[i], layout.z[i], size, i], i * 4);
      block.color.set(color, i * 3);
      block.state.set([-1, 1, 1, model.flags[i] & FLAG_INVALIDATED ? 1 : 0], i * 4);
      const broken = model.flags[i] & FLAG_BROKEN_LINK ? 1 : 0;
      // The first loaded thought has no loaded predecessor: a stub to the left.
      const p = Math.max(0, i - 1), stub = i ? 0 : STEP * (model.from ? 1.5 : 0);
      spine.x.set([layout.order[p] - stub, layout.time[p] - stub, layout.order[i], layout.time[i]], i * 4);
      spine.place.set([layout.y[p], layout.z[p], layout.y[i], layout.z[i]], i * 4);
      spine.a.set(colors[layout.lane[p]], i * 3);
      spine.b.set(color, i * 3);
      spine.state.set([-1, 1, 1, broken], i * 4);
    }

    const n = links.count;
    const arc = { x: new Float32Array(n * 4), ends: new Float32Array(n * 4), shape: new Float32Array(n * 4), color: new Float32Array(n * 3), style: new Float32Array(n * 4), state: new Float32Array(n * 4) };
    const kinds = model.kinds.map(name => ({ ...kindInfo(name), rgb: linear(kindInfo(name).color) }));
    const markers = [], pairs = new Map(), stubs = new Map();
    this.markerAt = new Map();
    for (let l = 0; l < n; l++) {
      const s = links.source[l], t = links.target[l], kind = kinds[links.kind[l]];
      const top = layout.y[s] + this.half[s] * 0.9;
      let to = t, extra = 0, y, z, lift = 0;
      if (t >= 0) {
        // Links between the same two thoughts fan out instead of hiding each other.
        const key = s * count + t, nth = pairs.get(key) ?? 0;
        pairs.set(key, nth + 1);
        lift = nth * 0.22;
        y = layout.y[t] + this.half[t] * 0.9;
        z = layout.z[t];
      } else {
        const nth = stubs.get(s) ?? 0;
        stubs.set(s, nth + 1);
        to = s;
        extra = -2.6 - 0.25 * nth;
        y = top + 2.2 + 1.5 * nth;
        z = layout.z[s];
        this.markerAt.set(l, [extra, y, z]);
        markers.push({ l, s, extra, y, z, end: links.end[l], rgb: kind.rgb });
      }
      arc.x.set([layout.order[s], layout.time[s], layout.order[to], layout.time[to]], l * 4);
      arc.ends.set([top, layout.z[s], y, z], l * 4);
      arc.shape.set([extra, lift, l, kind.strong ? 0.13 : 0.07], l * 4);
      arc.color.set(kind.rgb, l * 3);
      arc.style.set([kind.strong ? 1 : 0, kind.dash ? 1 : 0, links.active[l], t < 0 ? 1 : 0], l * 4);
      arc.state.set([-1, 1, 1, 0], l * 4);
    }
    const m = markers.length;
    const marker = { x: new Float32Array(m * 2), place: new Float32Array(m * 4), color: new Float32Array(m * 3), state: new Float32Array(m * 4), kind: new Float32Array(m) };
    markers.forEach((k, i) => {
      marker.x.set([layout.order[k.s], layout.time[k.s]], i * 2);
      marker.place.set([k.extra, k.y, k.z, k.l], i * 4);
      marker.color.set(k.rgb, i * 3);
      marker.state.set([-1, 1, 1, 0], i * 4);
      marker.kind[i] = k.end;
    });
    this.markers = markers;
    this.data = { block, spine, arc, marker };

    const M = this.materials;
    this.stateAttributes = { block: [], spine: [], arc: [], marker: [] };
    const bases = { box: boxGeometry(), stem: quads([0, 1]), spine: stripGeometry(20), spineFar: stripGeometry(8), arc: stripGeometry(48), arcFar: stripGeometry(14), quad: quads([0]) };
    this.modelDisposables = Object.values(bases);
    const chunked = (total, group, attributes, draws, extent) => {
      for (let at = 0; at < total; at += CHUNK) {
        const size = Math.min(CHUNK, total - at);
        const built = {};
        for (const [name, array, width] of attributes) {
          built[name] = new THREE.InstancedBufferAttribute(array.subarray(at * width, (at + size) * width), width);
        }
        built.aState.setUsage(THREE.DynamicDrawUsage);
        this.stateAttributes[group].push(built.aState);
        const meshes = [];
        for (const { base, material, pick, order, detail, overlay } of draws) {
          const g = new THREE.InstancedBufferGeometry();
          g.index = base.index;
          for (const name of Object.keys(base.attributes)) g.setAttribute(name, base.attributes[name]);
          for (const name of Object.keys(built)) g.setAttribute(name, built[name]);
          g.instanceCount = size;
          this.modelDisposables.push(g);
          meshes.push({ mesh: this.add(this.scene, g, material, order), detail, overlay });
          if (pick) meshes.push({ mesh: this.add(this.pickScene, g, pick, order), detail, overlay });
        }
        this.chunks.push({ meshes, state: built.aState.array, lit: false, ...extent(at, at + size) });
      }
    };
    const own = (a, b) => ({ first: a, last: b - 1, top: 9 });
    chunked(count, 'block', [['aX', block.x, 2], ['aPlace', block.place, 4], ['aColor', block.color, 3], ['aState', block.state, 4]],
      [{ base: bases.box, material: M.block, pick: M.pickBlock, order: 0 }, { base: bases.stem, material: M.stem, order: 3, overlay: true }], own);
    chunked(count, 'spine', [['aX', spine.x, 4], ['aPlace', spine.place, 4], ['aColorA', spine.a, 3], ['aColorB', spine.b, 3], ['aState', spine.state, 4]],
      [{ base: bases.spine, material: M.spine, order: 4, detail: 1, overlay: true }, { base: bases.spineFar, material: M.spine, order: 4, detail: 0, overlay: true }],
      (a, b) => ({ first: Math.max(0, a - 1), last: b - 1, top: 9 }));
    chunked(n, 'arc', [['aX', arc.x, 4], ['aEnds', arc.ends, 4], ['aShape', arc.shape, 4], ['aColor', arc.color, 3], ['aStyle', arc.style, 4], ['aState', arc.state, 4]],
      [{ base: bases.arc, material: M.arc, pick: M.pickArc, order: 5, detail: 1, overlay: true }, { base: bases.arcFar, material: M.arc, pick: M.pickArc, order: 5, detail: 0, overlay: true }],
      (a, b) => {
        let first = Infinity, last = 0;
        for (let l = a; l < b; l++) {
          const s = links.source[l], t = links.target[l] < 0 ? s : links.target[l];
          first = Math.min(first, s, t); last = Math.max(last, s, t);
        }
        return { first, last, top: 50 };
      });
    chunked(m, 'marker', [['aX', marker.x, 2], ['aPlace', marker.place, 4], ['aColor', marker.color, 3], ['aState', marker.state, 4], ['aKind', marker.kind, 1]],
      [{ base: bases.quad, material: M.marker, pick: M.pickMarker, order: 6, overlay: true }],
      (a, b) => ({ first: markers[a].s, last: markers[b - 1].s, top: 20 }));

    const lanes = new Float32Array(layout.lanes.length * 4);
    layout.lanes.forEach((lane, i) => lanes.set([lane.z, ...colors[i]], i * 4));
    const laneGeometry = geometry([0, -1, 0, 1, -1, 0, 1, 1, 0, 0, 1, 0], [0, 1, 2, 0, 2, 3]);
    laneGeometry.setAttribute('aLane', new THREE.InstancedBufferAttribute(lanes, 4));
    laneGeometry.instanceCount = layout.lanes.length;
    this.modelDisposables.push(laneGeometry);
    this.laneMesh = this.add(this.scene, laneGeometry, M.lane, 2);
  }

  clearModel() {
    for (const chunk of this.chunks) for (const { mesh } of chunk.meshes) mesh.removeFromParent();
    this.laneMesh?.removeFromParent();
    for (const item of this.modelDisposables ?? []) item.dispose();
    this.modelDisposables = [];
    this.chunks = [];
    this.model = null;
  }

  /**
   * What each thought and link shows: `depth` and `linkDepth` from an ancestry
   * walk (or null), and the visibility and search-match columns.
   */
  setState({ depth = null, linkDepth = null, visible, linkVisible, match = null, spineDepth = null }) {
    const { block, spine, arc, marker } = this.data;
    const { links } = this.model;
    for (let i = 0; i < this.model.count; i++) {
      block.state[i * 4] = depth ? depth[i] : -1;
      block.state[i * 4 + 1] = visible[i];
      block.state[i * 4 + 2] = match ? match[i] : 1;
      spine.state[i * 4] = spineDepth ? spineDepth[i] : -1;
      spine.state[i * 4 + 1] = visible[i];
      spine.state[i * 4 + 2] = match ? 0.45 : 1;
    }
    for (let l = 0; l < links.count; l++) {
      arc.state[l * 4] = linkDepth ? linkDepth[l] : -1;
      arc.state[l * 4 + 1] = linkVisible[l];
      arc.state[l * 4 + 2] = match ? match[links.source[l]] : 1;
    }
    this.markers.forEach((k, i) => {
      for (let c = 0; c < 3; c++) marker.state[i * 4 + c] = arc.state[k.l * 4 + c];
    });
    for (const list of Object.values(this.stateAttributes)) for (const a of list) a.needsUpdate = true;
    for (const chunk of this.chunks) {
      chunk.lit = false;
      for (let i = 0; i < chunk.state.length && !chunk.lit; i += 4) chunk.lit = chunk.state[i] >= 0;
    }
  }

  // ── Coordinates ──────────────────────────────────────────────────────────

  /** Layout X of thought `i` in the current blend of the two layouts. */
  layoutX(i) {
    const m = this.u.uMix.value;
    return this.layout.order[i] * (1 - m) + this.layout.time[i] * m;
  }

  /** Local (rendered) coordinates of thought `i`. */
  localOf(i, out = new THREE.Vector3()) {
    return out.set((this.layoutX(i) - this.origin.x) * this.u.uXs.value, this.layout.y[i], this.layout.z[i]);
  }

  /** Project local coordinates to CSS pixels; null behind the camera. */
  project(v) {
    const p = v.clone().applyMatrix4(this.camera.matrixWorldInverse);
    if (p.z > -0.05) return null;
    p.applyMatrix4(this.camera.projectionMatrix);
    return { x: (p.x * 0.5 + 0.5) * this.size.width, y: (0.5 - p.y * 0.5) * this.size.height };
  }

  /** Layout position `[x, z]` under a point of the screen, on the plane through the target height. */
  layoutAt(px, py, height = 2) {
    const ray = new THREE.Vector3((px / this.size.width) * 2 - 1, 1 - (py / this.size.height) * 2, 0.5)
      .unproject(this.camera).sub(this.camera.position).normalize();
    const t = (height - this.camera.position.y) / ray.y;
    if (!(t > 0) || t > 3000) return null;
    return [(this.camera.position.x + ray.x * t) / this.u.uXs.value + this.origin.x, this.camera.position.z + ray.z * t];
  }

  /** Aim the camera and update everything that depends on it. `nearest` is the thought at the target. */
  aim(orbit, nearest) {
    const { u, camera } = this, { now } = orbit;
    const { distance, xScale } = orbit.split(now.zoom);
    this.origin.index = nearest;
    this.origin.x = this.layoutX(nearest);
    u.uOrigin.value.set(this.layout.order[nearest], this.layout.time[nearest]);
    u.uXs.value = xScale;
    const [ox, oy, oz] = orbit.offset();
    const tx = (now.x - this.origin.x) * xScale;
    camera.near = Math.max(0.05, distance * 0.03);
    camera.far = distance * 7 + 260;
    camera.position.set(tx + ox, now.y + oy, now.z + oz);
    camera.lookAt(tx, now.y, now.z);
    camera.updateProjectionMatrix();
    camera.updateMatrixWorld();
    u.uPx.value = (this.size.height * this.size.ratio) / (2 * Math.tan((FOV * Math.PI) / 360));
    u.uFog.value.set(distance * 1.7 + 45, distance * 4.2 + 200);
    u.uRange.value = camera.far;
    u.uCenter.value.set(tx, 0, now.z);
    const last = this.model.count - 1;
    u.uChain.value.set((this.layoutX(0) - this.origin.x) * xScale, (this.layoutX(last) - this.origin.x) * xScale);
    const width = orbit.visibleWidth();
    u.uDensity.value = Math.min(1, Math.max(0, 1.25 - 0.42 * Math.log2(Math.max(1, width / STEP / 90))));
    u.uCrowd.value = Math.min(1, 700 / Math.min(this.model.count, width / STEP));
    const tick = tickStep(width / STEP, 14) * STEP;
    // Ten ticks: the period of both the heavier fifth line and the two-tone tiles.
    const phase = this.layout.order[nearest] / (tick * 10);
    u.uGrid.value.set(tick * xScale, (phase - Math.floor(phase)) * 10, 20, 1 - u.uMix.value);
    this.cull(width);
  }

  cull(width) {
    this.matrix.multiplyMatrices(this.camera.projectionMatrix, this.camera.matrixWorldInverse);
    this.frustum.setFromProjectionMatrix(this.matrix);
    const half = this.layout.depth / 2 + 4, detail = width / STEP < 700 ? 1 : 0;
    const xs = this.u.uXs.value;
    // With many thousands in view the chain and the arcs fade to nothing: draw
    // only the chunks that hold part of the selected ancestry.
    const crowded = this.u.uCrowd.value < 0.1;
    this.visibleChunks = 0;
    for (const chunk of this.chunks) {
      this.box.min.set((this.layoutX(chunk.first) - this.origin.x) * xs - 6, -1, -half);
      this.box.max.set((this.layoutX(chunk.last) - this.origin.x) * xs + 3, chunk.top, half);
      const inside = this.frustum.intersectsBox(this.box);
      if (inside) this.visibleChunks++;
      for (const { mesh, detail: level, overlay } of chunk.meshes) {
        mesh.visible = inside && (level === undefined || level === detail) && !(crowded && overlay && !chunk.lit);
      }
    }
  }

  // ── Drawing ──────────────────────────────────────────────────────────────

  pass(material, target) {
    this.postMesh.material = material;
    this.renderer.setRenderTarget(target);
    this.renderer.render(this.postScene, this.flat);
  }

  render() {
    const { renderer: r, down, post } = this;
    r.info.reset();
    r.setRenderTarget(this.main);
    r.clear();
    r.render(this.scene, this.camera);

    let source = this.main;
    down.forEach((target, i) => {
      const u = post.down.uniforms;
      u.uSource.value = source.texture;
      u.uTexel.value.set(1 / source.width, 1 / source.height);
      u.uFirst.value = i === 0 ? 1 : 0;
      this.pass(post.down, target);
      source = target;
    });
    for (let i = down.length - 1; i > 0; i--) {
      const u = post.up.uniforms;
      u.uSource.value = down[i].texture;
      u.uTexel.value.set(1 / down[i].width, 1 / down[i].height);
      u.uGain.value = 0.72;
      this.pass(post.up, down[i - 1]);
    }
    post.out.uniforms.uSource.value = this.main.texture;
    post.out.uniforms.uBloom.value = down[0].texture;
    this.pass(post.out, null);
  }

  /**
   * What is under a point (CSS pixels): `{ node }`, `{ link }` or null. Draws
   * item numbers into a 9x9 target and reads it back without stalling; while a
   * read is pending further calls return undefined.
   */
  async pick(x, y) {
    if (this.picking || this.disposed || !this.model) return undefined;
    this.picking = true;
    try {
      // Picking keeps at least one pixel per CSS pixel, whatever the picture has.
      const { renderer: r, camera, u } = this, { width, height } = this.size, ratio = Math.max(1, this.size.ratio), px = u.uPx.value;
      u.uPx.value = px * (ratio / this.size.ratio);
      const half = (PICK_SIZE - 1) / 2;
      camera.setViewOffset(width * ratio, height * ratio, Math.round(x * ratio) - half, Math.round(y * ratio) - half, PICK_SIZE, PICK_SIZE);
      r.setRenderTarget(this.pickTarget);
      r.setClearColor(0x000000, 0);
      r.clear();
      r.render(this.pickScene, camera);
      camera.clearViewOffset();
      u.uPx.value = px;
      r.setRenderTarget(null);
      await r.readRenderTargetPixelsAsync(this.pickTarget, 0, 0, PICK_SIZE, PICK_SIZE, this.pixels);
      let node = null, link = null, nodeAt = 99, linkAt = 99;
      for (let i = 0; i < PICK_SIZE * PICK_SIZE; i++) {
        const o = i * 4, p = this.pixels;
        const id = (p[o] | (p[o + 1] << 8) | (p[o + 2] << 16) | (p[o + 3] << 24)) >>> 0;
        if (!id) continue;
        const d = Math.hypot((i % PICK_SIZE) - half, Math.floor(i / PICK_SIZE) - half);
        if (id & LINK_BIT) { if (d < linkAt) { linkAt = d; link = id & ~LINK_BIT; } } else if (d < nodeAt) { nodeAt = d; node = id - 1; }
      }
      // A thought wins over an arc that passes in front of it.
      if (node !== null) return { node };
      return link !== null ? { link } : null;
    } catch {
      return null;
    } finally {
      this.picking = false;
    }
  }

  /** Give the context up without touching its objects, which a loss already destroyed. */
  abandon() {
    this.disposed = true;
    this.renderer.forceContextLoss();
  }

  dispose() {
    this.disposed = true;
    this.clearModel();
    for (const item of this.disposables) item.dispose();
    this.renderer.dispose();
    this.renderer.forceContextLoss();
  }
}
