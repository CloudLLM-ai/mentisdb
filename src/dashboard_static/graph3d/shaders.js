// GLSL of the 3D memory view (WebGL2, GLSL ES 3.00).
//
// Positions along X are given per instance for both layouts (order, time) and
// rebased on a floating origin near the camera before anything else happens, so
// thought 50,000 is as steady on screen as thought 0.

const COMMON = /* glsl */ `
  uniform vec2 uOrigin;     // layout X (order, time) of the local origin
  uniform float uMix;       // 0 order .. 1 time
  uniform float uXs;        // compression of X
  uniform float uPx;        // pixels per world unit at distance 1
  uniform float uPixelRatio;
  uniform float uTime;
  uniform float uSelected;  // 0..1, a selection is active
  uniform float uReveal;    // ancestry steps lit so far
  uniform float uSearch;    // 0..1, search results are shown
  uniform vec2 uHover;      // thought and link under the pointer, -1 none
  uniform vec2 uFog;        // start, end
  uniform float uCrowd;     // share of the overlay light left when tens of thousands overlap
  uniform float uDensity;   // 1 up close .. 0 when thousands are in view
  uniform float uRetro;     // 1 while the CRT is on
  uniform vec2 uScreen;     // drawn pixels

  // Whole-pixel corners, as on hardware without subpixel precision.
  vec4 snap(vec4 clip) {
    if (uRetro < 0.5 || clip.w <= 0.0) return clip;
    vec2 half_ = uScreen * 0.5;
    return vec4(floor(clip.xy / clip.w * half_ + 0.5) / half_ * clip.w, clip.zw);
  }

  float localX(vec2 x) { vec2 d = x - uOrigin; return mix(d.x, d.y, uMix) * uXs; }

  // 1 when this item belongs to the current focus, 0 when it must step back.
  float focus(float depth, float match) {
    float lit = depth < 0.0 ? 0.0 : clamp(uReveal - depth + 1.0, 0.0, 1.0);
    return mix(mix(1.0, match, uSearch), lit, uSelected);
  }
  // Brief flash as the ancestry wave arrives.
  float wave(float depth) {
    if (depth < 0.0 || uSelected < 0.5) return 0.0;
    float age = uReveal - depth;
    return age < -1.0 ? 0.0 : exp(-max(age, 0.0) * 1.1) * clamp(age + 1.0, 0.0, 1.0);
  }
`;

const SKY = /* glsl */ `
  // The dashboard's banded sky: blue at the horizon, in hard steps to navy.
  vec3 sky(vec3 dir) {
    float up = floor(clamp(dir.y / 0.42, 0.0, 1.0) * 7.0 + 0.5) / 7.0;
    float down = floor(clamp(-dir.y / 0.30, 0.0, 1.0) * 6.0 + 0.5) / 6.0;
    vec3 horizon = vec3(0.0075, 0.0225, 0.1100);
    return dir.y > 0.0 ? mix(horizon, vec3(0.0018, 0.0030, 0.0160), up) : mix(horizon, vec3(0.0024, 0.0042, 0.0210), down);
  }
  float fogAmount(float d) { return smoothstep(uFog.x, uFog.y, d); }
`;

const PICK_OUT = /* glsl */ `
  flat in uint vPick;
  layout(location = 0) out highp vec4 outColor;
  void main() {
    outColor = vec4(uvec4(vPick, vPick >> 8, vPick >> 16, vPick >> 24) & 255u) / 255.0;
  }
`;

// ── Thought blocks ───────────────────────────────────────────────────────────

export const BLOCK_VERTEX = /* glsl */ `
  ${COMMON}
  in vec2 aX;
  in vec4 aPlace;   // y, z, size, local index
  in vec3 aColor;
  in vec4 aState;   // ancestry depth, visible, search match, invalidated
  out vec3 vLocal, vWorld, vColor;
  flat out vec3 vNormal, vHalf;
  flat out vec4 vState;
  flat out vec2 vPixels;    // on screen: height, width
  flat out float vHover;
  flat out uint vPick;
  void main() {
    vec3 center = vec3(localX(aX), aPlace.xy);
    float px = uPx / max(distance(cameraPosition, center), 0.01);
    vHover = abs(aPlace.w - uHover.x) < 0.5 ? 1.0 : 0.0;
    float size = aPlace.z * mix(0.26, 1.0, aState.y) * (1.0 + 0.10 * vHover + 0.16 * wave(aState.x));
    // From afar a block keeps a readable size; it thins along X when X is compressed.
    float wide = max(min(size, 2.0 * uXs), 1.7 / px);
    float tall = max(size, mix(1.5, 3.4, aState.y) / px);
    vHalf = vec3(wide, tall, tall) * 0.5;
    vLocal = position * 2.0 * vHalf;
    vWorld = center + vLocal;
    vNormal = normal;
    vColor = aColor;
    vState = aState;
    vPixels = px * vec2(size, wide);
    vPick = uint(aPlace.w) + 1u;
    gl_Position = projectionMatrix * viewMatrix * vec4(vWorld, 1.0);
    #ifndef PICK
      gl_Position = snap(gl_Position);
    #endif
  }
`;

export const BLOCK_FRAGMENT = /* glsl */ `
  ${COMMON}
  ${SKY}
  in vec3 vLocal, vWorld, vColor;
  flat in vec3 vNormal, vHalf;
  flat in vec4 vState;
  flat in vec2 vPixels;
  flat in float vHover;
  layout(location = 0) out highp vec4 outColor;

  void main() {
    vec3 toCamera = cameraPosition - vWorld;
    float dist = length(toCamera);
    vec3 ray = -toCamera / dist;
    float small = min(vHalf.x, vHalf.y);

    vec3 toEdge = vHalf - abs(vLocal) + abs(vNormal) * 1e3;
    float edge = min(toEdge.x, min(toEdge.y, toEdge.z));
    float aa = fwidth(edge) + 1e-5;
    float line = 1.0 - smoothstep(small * 0.045, small * 0.045 + aa * 1.5, edge);

    // One flat tone per face, lit from the upper left; the front carries a gem inlay.
    float tone = vNormal.y > 0.5 ? 1.0 : vNormal.y < -0.5 ? 0.16 : abs(vNormal.z) > 0.5 ? 0.52 : 0.30;
    vec3 on = abs(vLocal / vHalf) * (1.0 - abs(vNormal));
    float inlay = 1.0 - step(0.62, on.x + on.y + on.z), heart = 1.0 - step(0.30, on.x + on.y + on.z);
    vec3 pale = mix(vColor, vec3(1.0), 0.45);
    vec3 solid = vColor * tone * (0.78 - 0.30 * inlay) + pale * tone * heart * 0.55;
    solid = mix(solid, pale * (0.30 + 0.70 * tone), line * 0.85);

    // Superseded: an empty, hatched shell with no core.
    float hatch = abs(fract((vLocal.x - vLocal.y + vLocal.z) / (small * 0.62)) - 0.5);
    float stripes = smoothstep(0.34, 0.42, hatch);
    vec3 grey = mix(vec3(dot(vColor, vec3(0.3, 0.5, 0.2))), vColor, 0.28);
    vec3 shell = grey * (0.04 + 0.07 * tone + 0.12 * stripes + 0.45 * line);

    // Below a few pixels only color and light are left.
    float near = smoothstep(5.0, 20.0, vPixels.x) * smoothstep(2.0, 6.0, vPixels.y);
    vec3 flatColor = vColor * (0.35 + 0.45 * tone) * mix(0.5, 1.0, uCrowd);
    vec3 color = mix(mix(flatColor, solid, near), mix(grey * (0.12 + 0.12 * tone), shell, near), vState.w);
    color = mix(vec3(0.02, 0.027, 0.04), color, vState.y);

    float lit = focus(vState.x, vState.z);
    vec3 back0 = sky(ray);
    color = mix(back0 + color * 0.10, color, lit);
    color += vColor * (wave(vState.x) * 0.9 + vHover * (0.22 + 0.5 * line));
    // The selected thought itself, and search hits, get a bright rim.
    float chosen = uSelected * (vState.x == 0.0 ? 1.0 : 0.0);
    float hit = uSearch * vState.z * (1.0 - uSelected);
    color += vec3(0.85, 0.93, 1.0) * max(chosen, hit * 0.55) * (line * 1.1 + 0.12);
    color = mix(color, back0, fogAmount(dist) * (1.0 - 0.75 * chosen));
    outColor = vec4(color, 1.0);
  }
`;

// ── Stem and pool of light under each block ─────────────────────────────────

export const STEM_VERTEX = /* glsl */ `
  ${COMMON}
  in vec2 aX;
  in vec4 aPlace;
  in vec3 aColor;
  in vec4 aState;
  out vec2 vUv;
  out vec3 vColor, vWorld;
  flat out float vPool, vAlpha;
  void main() {
    vec3 center = vec3(localX(aX), aPlace.xy);
    vec3 p;
    float dist = distance(cameraPosition, center);
    float px = uPx / max(dist, 0.01);
    vPool = position.z;
    vUv = position.xy;
    if (vPool > 0.5) {
      vec2 r = vec2(max(min(1.5, 2.6 * uXs), 0.2), 1.5) * aPlace.z;
      p = vec3(center.x + position.x * r.x, 0.012, center.z + position.y * r.y);
    } else {
      vec3 side = normalize(vec3(cameraPosition.z - center.z, 0.0, center.x - cameraPosition.x));
      float w = max(0.018, 0.55 / px);
      p = vec3(center.x, (position.y * 0.5 + 0.5) * (center.y - aPlace.z * 0.5), center.z) + side * position.x * w;
    }
    vColor = aColor;
    vWorld = p;
    vAlpha = focus(aState.x, aState.z) * aState.y * mix(1.0, 0.35, aState.w) * smoothstep(0.7, 5.0, px * aPlace.z * min(1.0, uXs * 2.0));
    gl_Position = vAlpha < 0.004 ? vec4(2.0, 2.0, 2.0, 1.0) : projectionMatrix * viewMatrix * vec4(p, 1.0);
  }
`;

export const STEM_FRAGMENT = /* glsl */ `
  ${COMMON}
  ${SKY}
  in vec2 vUv;
  in vec3 vColor, vWorld;
  flat in float vPool, vAlpha;
  layout(location = 0) out highp vec4 outColor;
  void main() {
    float a;
    if (vPool > 0.5) {
      float r = dot(vUv, vUv);
      a = exp(-r * 4.5) * (1.0 - smoothstep(0.7, 1.0, r)) * 0.20;
    } else {
      a = mix(0.05, 0.34, vUv.y * 0.5 + 0.5);
    }
    a *= vAlpha * (1.0 - fogAmount(distance(cameraPosition, vWorld)));
    outColor = vec4(vColor * a, 0.0);
  }
`;

// ── Ribbons: the hash chain and the arcs ─────────────────────────────────────

const RIBBON = /* glsl */ `
  // Offset a point of a curve toward the side of the screen, never thinner than
  // minPx nor thicker than maxPx; returns how much of that width is real, to fade instead of flicker.
  vec3 widen(vec3 p, vec3 tangent, float side, float width, float minPx, float maxPx, out float cover) {
    vec3 look = cameraPosition - p;
    float px = uPx / max(length(look), 0.01);
    float w = clamp(width, minPx / px, maxPx / px);
    cover = clamp(width / w, 0.0, 1.0);
    vec3 across = cross(tangent, look);
    return p + across * (side * 0.5 * w / max(length(across), 1e-5));
  }
`;

export const SPINE_VERTEX = /* glsl */ `
  ${COMMON}
  ${RIBBON}
  in vec4 aX;       // previous (order, time), this (order, time)
  in vec4 aPlace;   // previous y, z, this y, z
  in vec3 aColorA, aColorB;
  in vec4 aState;   // focus depth, visible, search match, broken
  out vec2 vUv;
  out vec3 vColor, vWorld;
  out float vCover, vAlong;
  flat out vec4 vState;
  flat out float vLength;
  void main() {
    vec3 a = vec3(localX(aX.xy), aPlace.xy), b = vec3(localX(aX.zw), aPlace.zw);
    // Leaves and enters along X, like a conductor on a board.
    float reach = max((b.x - a.x) * 0.55, 0.0);
    vec3 c = a + vec3(reach, 0, 0), d = b - vec3(reach, 0, 0);
    float t = position.x, s = 1.0 - t;
    vec3 p = s*s*s*a + 3.0*s*s*t*c + 3.0*s*t*t*d + t*t*t*b;
    vec3 tangent = 3.0*s*s*(c - a) + 6.0*s*t*(d - c) + 3.0*t*t*(b - d) + vec3(1e-4, 0, 0);
    vLength = distance(a, b);
    vAlong = t * vLength;
    vec3 world = widen(p, tangent, position.y, 0.26, 1.15, 1e4, vCover);
    vUv = vec2(t, position.y);
    vColor = mix(aColorA, aColorB, t);
    vWorld = world;
    vState = aState;
    gl_Position = projectionMatrix * viewMatrix * vec4(world, 1.0);
  }
`;

export const SPINE_FRAGMENT = /* glsl */ `
  ${COMMON}
  ${SKY}
  in vec2 vUv;
  in vec3 vColor, vWorld;
  in float vCover, vAlong;
  flat in vec4 vState;
  flat in float vLength;
  layout(location = 0) out highp vec4 outColor;

  // Links of a chain: face-on ovals joined by edge-on bars.
  float chain(vec2 p, float aa) {
    float period = 0.46;
    float cell = p.x / period;
    vec2 q = vec2((fract(cell) - 0.5) * period, p.y);
    float oval = length(vec2(max(abs(q.x) - 0.17, 0.0), q.y)) - 0.082;
    float ring = abs(oval) - 0.026;
    vec2 r = vec2((fract(cell + 0.5) - 0.5) * period, p.y);
    float bar = length(vec2(max(abs(r.x) - 0.10, 0.0), r.y)) - 0.030;
    return 1.0 - smoothstep(-aa, aa, min(ring, bar)) * 0.92;
  }

  void main() {
    float dist = distance(cameraPosition, vWorld);
    float widthPx = 0.26 * uPx / dist;
    float aa = 0.75 * 0.26 / max(widthPx, 1.0);
    float links = chain(vec2(vAlong, vUv.y * 0.13), aa);
    float line = 1.0 - smoothstep(0.30, 1.0, abs(vUv.y));
    float close = smoothstep(7.0, 16.0, widthPx);
    float a = mix(line * mix(0.42, 0.8, vCover), links, close);
    // Long jumps between far lanes step back, so the chain reads as a line, not a hatch.
    a *= mix(0.62, 1.0, close) / (1.0 + vLength * 0.030) * mix(0.42, 1.0, uDensity) * mix(uCrowd, 1.0, uSelected);

    vec3 color = mix(vColor, vec3(0.62, 0.74, 0.95), 0.45);
    color *= 0.62 + 0.38 * sqrt(max(1.0 - vUv.y * vUv.y, 0.0));
    float broken = vState.w;
    if (broken > 0.5) {
      float gap = abs(vUv.x - 0.5) * vLength;
      float jag = 0.10 * sin(vUv.y * 9.0) + 0.42;
      a = (1.0 - smoothstep(0.25, 1.0, abs(vUv.y))) * smoothstep(jag, jag + 0.05, gap) * 1.6;
      color = vec3(1.0, 0.10, 0.08) * 1.5;
    }
    float lit = focus(vState.x, vState.z);
    a *= mix(0.16, 1.0, lit) * mix(0.55, 1.0, vState.y);
    color += color * uSelected * (vState.x == 0.0 ? 1.4 : 0.0);
    a = clamp(a, 0.0, 1.0) * (1.0 - fogAmount(dist));
    outColor = vec4(color * a, a * 0.75);
  }
`;

export const ARC_VERTEX = /* glsl */ `
  ${COMMON}
  ${RIBBON}
  in vec4 aX;       // source (order, time), target (order, time)
  in vec4 aEnds;    // source y, z, target y, z
  in vec4 aShape;   // extra x of the target, extra height, link index, width
  in vec3 aColor;
  in vec4 aStyle;   // strong, dashed, in force, ends in a marker
  in vec4 aState;   // ancestry step, visible, search match, unused
  out vec2 vUv;
  out vec3 vColor, vWorld;
  out float vCover;
  flat out vec4 vStyle, vState;
  flat out float vLength, vHover;
  flat out uint vPick;
  void main() {
    vec3 a = vec3(localX(aX.xy), aEnds.xy), b = vec3(localX(aX.zw) + aShape.x, aEnds.zw);
    float span = distance(a, b);
    float strong = aStyle.x;
    float height = aStyle.w > 0.5 ? 0.7 : (0.9 + (0.46 + 0.10 * strong) * pow(span, 0.80)) * (1.0 + aShape.y);
    height = min(height, 38.0 + 10.0 * aShape.y);
    float t = position.x;
    vec3 p = mix(a, b, t) + vec3(0.0, height * 4.0 * t * (1.0 - t), 0.0);
    vec3 tangent = b - a + vec3(1e-4, height * 4.0 * (1.0 - 2.0 * t), 0.0);
    vHover = abs(aShape.z - uHover.y) < 0.5 ? 1.0 : 0.0;
    float lit = focus(aState.x, aState.z), scale = uPixelRatio;
    #ifdef PICK
      vec3 world = widen(p, tangent, position.y, aShape.w, 9.0, 60.0, vCover);
    #else
      vec3 world = widen(p, tangent, position.y, aShape.w * (1.0 + 0.6 * vHover), scale * (1.3 + 0.9 * strong + 1.2 * vHover + 1.0 * uSelected * lit), scale * (7.0 + 5.0 * strong), vCover);
    #endif
    vLength = span + height * 1.6;
    vUv = vec2(t, position.y);
    vColor = aColor;
    vWorld = world;
    vStyle = aStyle;
    vState = aState;
    vPick = (1u << 30) | uint(aShape.z);
    bool hidden = aState.y < 0.5;
    #ifdef PICK
      hidden = hidden || lit < 0.5 || (uDensity < 0.25 && uSelected < 0.5);
    #else
      // Thousands of quiet arcs in one view would only be haze.
      hidden = hidden || lit * mix(0.02, 1.0, max(uDensity, max(strong, uSelected))) < 0.015;
    #endif
    gl_Position = hidden ? vec4(2.0, 2.0, 2.0, 1.0) : projectionMatrix * viewMatrix * vec4(world, 1.0);
  }
`;

export const ARC_FRAGMENT = /* glsl */ `
  ${COMMON}
  ${SKY}
  in vec2 vUv;
  in vec3 vColor, vWorld;
  in float vCover;
  flat in vec4 vStyle, vState;
  flat in float vLength, vHover;
  layout(location = 0) out highp vec4 outColor;
  void main() {
    float strong = vStyle.x;
    float across = abs(vUv.y);
    float body = 1.0 - smoothstep(0.35, 1.0, across);
    float heart = 1.0 - smoothstep(0.0, 0.45, across);
    float along = vUv.x * vLength;

    // Light runs from the newer thought to the older one it points at.
    float period = 9.0 + 3.0 * strong;
    float f = fract((along - uTime * (3.4 + 1.6 * strong)) / period + vState.z * 0.13);
    float pulse = pow(f, 7.0) * (1.0 - smoothstep(0.965, 1.0, f));

    float chosen = uSelected * focus(vState.x, 1.0);
    float a = mix(0.17, 0.46, strong) + 0.42 * chosen + 0.4 * vHover;
    a *= mix(0.6, 1.0, vCover);
    a = a * body + pulse * body * (0.55 + 0.35 * strong + 0.5 * chosen);
    if (vStyle.y > 0.5) a *= smoothstep(0.30, 0.40, abs(fract(along / 1.1) - 0.5) * 2.0) * 0.9 + 0.1;
    if (vStyle.z < 0.5) a *= 0.55 * step(0.5, fract(along / 0.5));
    a *= smoothstep(0.0, 0.03, vUv.x) * mix(1.0, 0.75, vUv.x);

    float round = 0.62 + 0.38 * sqrt(max(1.0 - across * across, 0.0));
    vec3 color = vColor * (0.85 + 0.25 * strong) * round + vec3(0.8, 0.9, 1.0) * (pulse * 0.55 + heart * 0.10 * (strong + chosen));
    float lit = focus(vState.x, vState.z);
    a *= lit * mix(mix(0.10, 0.32, strong) * uCrowd, 1.0, max(uDensity, uSelected));
    a = clamp(a * (1.0 - fogAmount(distance(cameraPosition, vWorld))), 0.0, 1.0);
    outColor = vec4(color * a, a * 0.30);
  }
`;

// ── Markers: where a link leaves the loaded chain ────────────────────────────

export const MARKER_VERTEX = /* glsl */ `
  ${COMMON}
  in vec2 aX;
  in vec4 aPlace;   // extra x, y, z, link index
  in vec3 aColor;
  in vec4 aState;   // as the arc
  in float aKind;   // END.OUTSIDE, FOREIGN or MISSING
  out vec2 vUv;
  out vec3 vColor;
  flat out float vKind, vLit, vDist, vHover;
  flat out uint vPick;
  void main() {
    vec3 center = vec3(localX(aX) + aPlace.x, aPlace.yz);
    vDist = distance(cameraPosition, center);
    vHover = abs(aPlace.w - uHover.y) < 0.5 ? 1.0 : 0.0;
    float size = max(0.62, 5.5 * vDist / uPx) * (1.0 + 0.25 * vHover);
    vec4 view = viewMatrix * vec4(center, 1.0);
    view.xy += position.xy * size;
    vUv = position.xy;
    vColor = aColor;
    vKind = aKind;
    vLit = focus(aState.x, aState.z);
    vPick = (1u << 30) | uint(aPlace.w);
    bool hidden = aState.y < 0.5 || vLit < 0.02 || uDensity < 0.08 && uSelected < 0.5;
    gl_Position = hidden ? vec4(2.0, 2.0, 2.0, 1.0) : projectionMatrix * view;
  }
`;

export const MARKER_FRAGMENT = /* glsl */ `
  ${COMMON}
  ${SKY}
  in vec2 vUv;
  in vec3 vColor;
  flat in float vKind, vLit, vDist, vHover;
  layout(location = 0) out highp vec4 outColor;
  float stroke(float d, float w) { float aa = fwidth(d); return 1.0 - smoothstep(w - aa, w + aa, abs(d)); }
  void main() {
    float r = length(vUv), a;
    vec3 color = vColor;
    if (vKind < 1.5) {
      // Outside the loaded window: an arrowhead toward older thoughts.
      float d = abs(vUv.y) * 0.8 - (vUv.x + 0.45);
      a = max(stroke(d, 0.09), stroke(d + 0.42, 0.09)) * step(r, 0.95) * 0.9;
    } else if (vKind < 2.5) {
      // Another chain: a portal.
      float spin = atan(vUv.y, vUv.x) + uTime * 0.7;
      a = stroke(r - 0.62, 0.075) + stroke(r - 0.88, 0.04) * smoothstep(0.1, 0.3, sin(spin * 3.0));
      a += exp(-r * r * 7.0) * 0.75;
    } else {
      // Missing: a crossed-out hollow.
      float x = min(abs(vUv.x + vUv.y), abs(vUv.x - vUv.y)) * 0.7071;
      a = stroke(x, 0.085) * step(r, 0.58) + stroke(r - 0.80, 0.06);
      color = vec3(1.0, 0.13, 0.10);
    }
    a = clamp(a, 0.0, 1.0) * vLit * (1.0 - fogAmount(vDist));
    if (a < 0.004) discard;
    outColor = vec4(color * a * (1.15 + 0.8 * vHover), a * 0.6);
  }
`;

// ── Lanes, floor, sky ────────────────────────────────────────────────────────

export const LANE_VERTEX = /* glsl */ `
  ${COMMON}
  in vec4 aLane;    // z, rgb
  uniform vec2 uChain;  // local X of the first and the last thought
  uniform float uRange;
  out vec3 vWorld;
  out vec3 vColor;
  out float vAcross;
  void main() {
    float x = mix(max(uChain.x - 2.0, -uRange), min(uChain.y + 2.0, uRange), position.x);
    vec3 p = vec3(x, 0.004, aLane.x + position.y * 1.0);
    vWorld = p;
    vColor = aLane.yzw;
    vAcross = position.y;
    gl_Position = projectionMatrix * viewMatrix * vec4(p, 1.0);
  }
`;

export const LANE_FRAGMENT = /* glsl */ `
  ${COMMON}
  ${SKY}
  uniform vec2 uChain;
  in vec3 vWorld;
  in vec3 vColor;
  in float vAcross;
  layout(location = 0) out highp vec4 outColor;
  void main() {
    float w = fwidth(vAcross);
    float center = 1.0 - smoothstep(0.0, max(0.018, w * 1.3), abs(vAcross));
    float band = 1.0 - smoothstep(0.82, 1.0, abs(vAcross));
    float a = band * 0.013 + center * 0.17 * clamp(0.02 / max(w, 0.001), 0.25, 1.0);
    a *= smoothstep(0.0, 3.0, vWorld.x - uChain.x + 2.0) * smoothstep(0.0, 3.0, uChain.y + 2.0 - vWorld.x);
    a *= (1.0 - fogAmount(distance(cameraPosition, vWorld))) * mix(1.0, 0.35, uSelected);
    outColor = vec4(vColor * a, a * 0.2);
  }
`;

export const FLOOR_VERTEX = /* glsl */ `
  uniform float uRange;
  uniform vec3 uCenter;
  out vec3 vWorld;
  void main() {
    vWorld = vec3(position.x * uRange + uCenter.x, 0.0, position.y * uRange + uCenter.z);
    gl_Position = projectionMatrix * viewMatrix * vec4(vWorld, 1.0);
  }
`;

export const FLOOR_FRAGMENT = /* glsl */ `
  ${COMMON}
  ${SKY}
  uniform vec4 uGrid;   // spacing in X (local), phase, spacing in Z, strength of X lines
  in vec3 vWorld;
  layout(location = 0) out highp vec4 outColor;
  float lines(float v, float width) {
    float w = fwidth(v);
    float d = abs(fract(v - 0.5) - 0.5);
    float a = 1.0 - smoothstep(width * w, (width + 1.0) * w, d);
    return a * (1.0 - smoothstep(0.25, 0.7, w));
  }
  // Two-tone tiles, averaged over the pixel so that far ones melt instead of flickering.
  float tiles(vec2 p) {
    vec2 w = fwidth(p) + 1e-4;
    vec2 i = 2.0 * (abs(fract((p - 0.5 * w) * 0.5) - 0.5) - abs(fract((p + 0.5 * w) * 0.5) - 0.5)) / w;
    return 0.5 - 0.5 * i.x * i.y;
  }
  void main() {
    vec3 look = vWorld - cameraPosition;
    float dist = length(look);
    float gx = vWorld.x / uGrid.x + uGrid.y;
    float gz = vWorld.z / uGrid.z;
    float a = lines(gx * 0.2, 0.5) * 0.050 * uGrid.w + tiles(vec2(gx, gz)) * 0.075 * mix(0.4, 1.0, uGrid.w);
    float fade = 1.0 - smoothstep(uFog.x * 0.5, uFog.y * 0.92, dist);
    vec3 color = vec3(0.10, 0.24, 0.95);
    // A soft sheen where the floor meets the light.
    float sheen = pow(1.0 - abs(look.y) / dist, 4.0) * 0.010;
    outColor = vec4(color * (a * 0.55 + sheen) * fade, 0.0);
  }
`;

export const SKY_VERTEX = /* glsl */ `
  out vec3 vRay;
  void main() {
    vec4 far = inverse(projectionMatrix) * vec4(position.xy, 1.0, 1.0);
    vRay = transpose(mat3(viewMatrix)) * (far.xyz / far.w);
    gl_Position = vec4(position.xy, 1.0, 1.0);
  }
`;

export const SKY_FRAGMENT = /* glsl */ `
  uniform vec2 uFog;
  ${SKY}
  in vec3 vRay;
  layout(location = 0) out highp vec4 outColor;
  float hash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
  void main() {
    vec3 ray = normalize(vRay);
    vec3 color = sky(ray);
    // A few square stars above the horizon.
    vec2 cell = vec2(atan(ray.z, ray.x) * 40.0, ray.y * 40.0), at = fract(cell) - 0.5;
    float pick = hash(floor(cell));
    float star = step(0.955, pick) * step(max(abs(at.x), abs(at.y)), 0.05) * step(0.06, ray.y);
    outColor = vec4(color + vec3(0.35, 0.55, 0.9) * star * (pick - 0.93) * 12.0, 1.0);
  }
`;

// ── Post-processing: bloom and output ────────────────────────────────────────

export const SCREEN_VERTEX = /* glsl */ `
  out vec2 vUv;
  void main() { vUv = position.xy * 0.5 + 0.5; gl_Position = vec4(position.xy, 0.0, 1.0); }
`;

export const DOWN_FRAGMENT = /* glsl */ `
  uniform sampler2D uSource;
  uniform vec2 uTexel;
  uniform float uFirst;
  in vec2 vUv;
  layout(location = 0) out highp vec4 outColor;
  vec3 at(float x, float y) { return min(texture(uSource, vUv + uTexel * vec2(x, y)).rgb, vec3(12.0)); }
  // Weighting by brightness keeps single hot pixels from sparkling.
  vec3 tame(vec3 c) { return c / (1.0 + max(c.r, max(c.g, c.b))); }
  void main() {
    vec3 a = at(-2.0, 2.0), b = at(0.0, 2.0), c = at(2.0, 2.0);
    vec3 d = at(-2.0, 0.0), e = at(0.0, 0.0), f = at(2.0, 0.0);
    vec3 g = at(-2.0, -2.0), h = at(0.0, -2.0), i = at(2.0, -2.0);
    vec3 j = at(-1.0, 1.0), k = at(1.0, 1.0), l = at(-1.0, -1.0), m = at(1.0, -1.0);
    vec3 color;
    if (uFirst > 0.5) {
      color = tame((j + k + l + m) * 0.25) * 0.5 + (tame((a + b + d + e) * 0.25) + tame((b + c + e + f) * 0.25)
        + tame((d + e + g + h) * 0.25) + tame((e + f + h + i) * 0.25)) * 0.125;
      color /= max(1.0 - max(color.r, max(color.g, color.b)), 0.05);
      float v = max(color.r, max(color.g, color.b));
      color *= smoothstep(0.16, 0.95, v);
    } else {
      color = e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;
    }
    outColor = vec4(color, 1.0);
  }
`;

export const UP_FRAGMENT = /* glsl */ `
  uniform sampler2D uSource;
  uniform vec2 uTexel;
  uniform float uGain;
  in vec2 vUv;
  layout(location = 0) out highp vec4 outColor;
  vec3 at(float x, float y) { return texture(uSource, vUv + uTexel * vec2(x, y)).rgb; }
  void main() {
    vec3 color = at(0.0, 0.0) * 4.0 + (at(-1.0, 0.0) + at(1.0, 0.0) + at(0.0, -1.0) + at(0.0, 1.0)) * 2.0
      + at(-1.0, -1.0) + at(1.0, -1.0) + at(-1.0, 1.0) + at(1.0, 1.0);
    outColor = vec4(color / 16.0 * uGain, 1.0);
  }
`;

export const OUTPUT_FRAGMENT = /* glsl */ `
  uniform sampler2D uSource, uBloom;
  uniform float uGlow, uRetro;
  in vec2 vUv;
  layout(location = 0) out highp vec4 outColor;
  // Identity up to 0.6, then a soft shoulder that keeps the hue.
  vec3 tone(vec3 c) {
    float peak = max(c.r, max(c.g, c.b));
    if (peak <= 0.6) return c;
    float mapped = 1.0 - 0.16 / (peak - 0.6 + 0.4);
    vec3 scaled = c * mapped / peak;
    return mix(scaled, vec3(mapped), clamp((peak - 1.0) * 0.16, 0.0, 0.6));
  }
  vec3 encode(vec3 c) {
    return mix(c * 12.92, 1.055 * pow(max(c, 1e-5), vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c));
  }
  void main() {
    vec3 color = texture(uSource, vUv).rgb + texture(uBloom, vUv).rgb * uGlow;
    vec2 q = vUv - 0.5;
    color *= 1.0 - dot(q, q) * 0.35;
    color = encode(tone(color));
    if (uRetro > 0.5) {
      // 15-bit color with a 4 by 4 ordered dither.
      ivec2 at = ivec2(gl_FragCoord.xy) & 3, x = at ^ at.yy;
      int rank = ((x.x & 1) << 3) | ((at.y & 1) << 2) | (x.x & 2) | ((at.y & 2) >> 1);
      outColor = vec4(floor(color * 31.0 + (float(rank) + 0.5) / 16.0) / 31.0, 1.0);
      return;
    }
    // Dithering hides the steps of a dark 8-bit gradient.
    float noise = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    outColor = vec4(color + (noise - 0.5) / 255.0, 1.0);
  }
`;

export { PICK_OUT };
