// Data model of the 3D memory view: decoding, layout and link walking.
// Pure functions, no DOM and no WebGL, so tests run this file under node.

/** Distance along X between two consecutive thoughts in order mode. */
export const STEP = 2.5;
/** Distance along Z between two lanes of one family, and extra between families. */
export const LANE_GAP = 2.3;
export const FAMILY_GAP = 1.3;
/** Height of a thought of importance 0, and the range importance adds. */
export const BASE_Y = 1.5;
export const IMPORTANCE_Y = 6.5;

export const FLAG_INVALIDATED = 1;
export const FLAG_BROKEN_LINK = 2;

/**
 * Lane families from the back of the scene to the front. The colors are the
 * ones the dashboard gives the badges of these types; types of one family get
 * shades of it.
 */
export const FAMILIES = [
  { key: 'governance', label: 'Governance', color: '#a9b6e6', types: ['AccessPolicy'] },
  { key: 'preference', label: 'Preference', color: '#ffab6b', types: ['PreferenceUpdate', 'UserTrait', 'RelationshipUpdate'] },
  { key: 'knowledge', label: 'Knowledge', color: '#7cc7ff', types: ['FactLearned', 'Finding', 'PatternDetected', 'Insight', 'LLMExtracted'] },
  { key: 'inquiry', label: 'Inquiry', color: '#c3a6ff', types: ['Wonder', 'Question', 'Idea', 'Hypothesis', 'Experiment', 'Surprise'] },
  { key: 'planning', label: 'Planning', color: '#ffc83c', types: ['Goal', 'Constraint', 'Plan', 'Subgoal', 'Decision', 'StrategyShift'] },
  { key: 'action', label: 'Action', color: '#5ef08a', types: ['ActionTaken', 'TaskComplete'] },
  { key: 'state', label: 'State', color: '#30f0cc', types: ['Checkpoint', 'StateSnapshot', 'Handoff', 'Summary'] },
  { key: 'correction', label: 'Correction', color: '#ff8a9d', types: ['Mistake', 'AssumptionInvalidated', 'Correction', 'Reframe', 'LessonLearned'] },
];
/** Where a type this file does not know lands, so no thought is ever hidden. */
export const OTHER_FAMILY = { key: 'other', label: 'Other', color: '#a9b6e6', types: [] };

/**
 * Relation kinds. `strong` kinds replace their target and stand out; `dash`
 * draws a broken line.
 */
export const KINDS = {
  supersedes: { label: 'supersedes', color: '#ffab6b', strong: true },
  corrects: { label: 'corrects', color: '#ff8a9d', strong: true },
  invalidates: { label: 'invalidates', color: '#ff5c74', strong: true, dash: true },
  contradicts: { label: 'contradicts', color: '#ff9ae0', dash: true },
  supports: { label: 'supports', color: '#5ef08a' },
  derived_from: { label: 'derived from', color: '#7cc7ff' },
  continues_from: { label: 'continues from', color: '#30f0cc' },
  caused_by: { label: 'caused by', color: '#ffc83c' },
  summarizes: { label: 'summarizes', color: '#d5defa' },
  branches_from: { label: 'branches from', color: '#c3a6ff' },
  references: { label: 'references', color: '#8fb0ff' },
  related_to: { label: 'related to', color: '#a9b6e6' },
  ref: { label: 'ref', color: '#8fb0ff' },
};
const OTHER_KIND = { label: 'linked to', color: '#a9b6e6' };

export function kindInfo(name) {
  return Object.hasOwn(KINDS, name) ? KINDS[name] : { ...OTHER_KIND, label: String(name) };
}

/** Where a link ends when its target is not a loaded thought. */
export const END = { LOADED: 0, OUTSIDE: 1, FOREIGN: 2, MISSING: 3 };

export function hexToRgb(hex) {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** Shade `n` of `count` of a color: the hue turns a little, lightness steps. */
export function shade(hex, n, count) {
  const [r, g, b] = hexToRgb(hex);
  const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
  let l = (max + min) / 2;
  const s = d === 0 ? 0 : d / (1 - Math.abs(2 * l - 1));
  let h = 0;
  if (d) h = max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  const t = count > 1 ? n / (count - 1) - 0.5 : 0;
  h = (h + t * 0.36 + 6) % 6;
  l = Math.min(0.86, Math.max(0.3, l + t * 0.16));
  const c = (1 - Math.abs(2 * l - 1)) * s, x = c * (1 - Math.abs((h % 2) - 1)), m = l - c / 2;
  const rgb = [[c, x, 0], [x, c, 0], [0, c, x], [0, x, c], [x, 0, c], [c, 0, x]][Math.floor(h) % 6];
  return '#' + rgb.map(v => Math.round((v + m) * 255).toString(16).padStart(2, '0')).join('');
}

/**
 * The requests that load `count` thoughts around `center` (default: the head)
 * of a chain of `total`: `[{ from, limit }]`, oldest first.
 */
export function planWindow(total, count, pageSize, center = total - 1) {
  const size = Math.min(total, count);
  const from = Math.max(0, Math.min(total - size, Math.round(center - size / 2)));
  const pages = [];
  for (let at = from; at < from + size; at += pageSize) {
    pages.push({ from: at, limit: Math.min(pageSize, from + size - at) });
  }
  return pages;
}

/** Extra distance a pause between two thoughts adds in time mode: log-compressed. */
export function gapWidth(ms) {
  const minutes = Math.max(0, ms) / 60000;
  return minutes < 5 ? 0 : Math.min(26, 2.4 * Math.log2(minutes / 5 + 1));
}

/**
 * Join pages of the graph endpoint (contiguous, oldest first) into one model.
 * Every index in it is local: 0 is the first loaded thought.
 */
export function buildModel(pages) {
  const first = pages[0];
  const count = pages.reduce((n, page) => n + page.count, 0);
  const model = {
    chainKey: first.chain_key, total: Math.max(...pages.map(p => p.total)), from: first.from, count,
    ids: [], labels: [], agents: [], types: [],
    type: new Uint8Array(count), agent: new Uint32Array(count),
    importance: new Float32Array(count), time: new Float64Array(count), flags: new Uint8Array(count),
    kinds: [], externals: [],
  };
  const agentIds = new Map(), typeIds = new Map(), kindIds = new Map();
  const number = (map, list, name) => {
    if (!map.has(name)) { map.set(name, list.length); list.push(name); }
    return map.get(name);
  };
  const source = [], target = [], kind = [], active = [], external = [], end = [];
  let at = 0;
  for (const page of pages) {
    if (page.from !== first.from + at) throw new Error('graph pages are not contiguous');
    const t = page.thoughts;
    for (let i = 0; i < page.count; i++, at++) {
      model.ids.push(t.id[i]);
      model.labels.push(t.label[i]);
      model.type[at] = number(typeIds, model.types, page.types[t.type[i]] ?? 'Unknown');
      model.agent[at] = number(agentIds, model.agents, page.agents[t.agent[i]]);
      const importance = Number(t.importance[i]);
      model.importance[at] = Number.isFinite(importance) ? Math.min(1, Math.max(0, importance)) : 0;
      model.time[at] = t.timestamp[i];
      model.flags[at] = t.flags[i];
    }
    for (const [from, kindNumber, to, inForce] of page.links) {
      source.push(from - first.from);
      kind.push(number(kindIds, model.kinds, page.relation_kinds[kindNumber] ?? 'related_to'));
      active.push(inForce ? 1 : 0);
      const local = to - first.from;
      if (to >= 0 && local >= 0 && local < count) {
        target.push(local); external.push(-1); end.push(END.LOADED);
      } else {
        const what = to >= 0 ? { index: to } : page.externals[-1 - to];
        target.push(-1);
        external.push(model.externals.length);
        model.externals.push(what);
        end.push(to >= 0 ? END.OUTSIDE : what.chain_key ? END.FOREIGN : END.MISSING);
      }
    }
  }
  model.links = {
    count: source.length,
    source: Int32Array.from(source), target: Int32Array.from(target), kind: Uint8Array.from(kind),
    active: Uint8Array.from(active), external: Int32Array.from(external), end: Uint8Array.from(end),
  };
  model.idToLocal = new Map(model.ids.map((id, i) => [id, i]));
  model.outgoing = adjacency(count, model.links.source);
  model.incoming = adjacency(count, model.links.target);
  return model;
}

/** Links grouped by one end: those of thought `i` are `list[start[i]..start[i+1]]`. */
function adjacency(count, ends) {
  const start = new Uint32Array(count + 1);
  for (const end of ends) if (end >= 0) start[end + 1]++;
  for (let i = 0; i < count; i++) start[i + 1] += start[i];
  const list = new Uint32Array(start[count]), next = start.slice();
  ends.forEach((end, link) => { if (end >= 0) list[next[end]++] = link; });
  return { start, list };
}

export function linksAt(side, i) {
  return side.list.subarray(side.start[i], side.start[i + 1]);
}

/**
 * Positions: X for both modes, Y from importance, Z from the lane of the type.
 * Only types that occur get a lane.
 */
export function layoutModel(model) {
  const { count } = model;
  const present = new Set(model.types);
  const known = new Set(FAMILIES.flatMap(f => f.types));
  const families = [...FAMILIES, { ...OTHER_FAMILY, types: model.types.filter(t => !known.has(t)) }];
  const lanes = [];
  let z = 0;
  for (const family of families) {
    const types = family.types.filter(t => present.has(t));
    if (!types.length) continue;
    if (lanes.length) z += FAMILY_GAP;
    for (const type of types) {
      const color = shade(family.color, family.types.indexOf(type), family.types.length);
      lanes.push({ type, family, color, z, count: 0 });
      z += LANE_GAP;
    }
  }
  const depth = Math.max(0, z - LANE_GAP);
  for (const lane of lanes) lane.z -= depth / 2;
  const laneByType = model.types.map(t => lanes.findIndex(l => l.type === t));
  const layout = {
    lanes, depth, lane: new Uint8Array(count),
    order: new Float32Array(count), time: new Float32Array(count),
    y: new Float32Array(count), z: new Float32Array(count),
  };
  let x = 0;
  for (let i = 0; i < count; i++) {
    const lane = laneByType[model.type[i]];
    lanes[lane].count++;
    layout.lane[i] = lane;
    layout.order[i] = i * STEP;
    if (i) x += STEP + gapWidth(model.time[i] - model.time[i - 1]);
    layout.time[i] = x;
    layout.y[i] = BASE_Y + model.importance[i] * IMPORTANCE_Y;
    layout.z[i] = lanes[lane].z;
  }
  return layout;
}

/**
 * Follow links back from `start`, breadth first: `depth[i]` is the number of
 * steps to thought `i` (-1: not reached), `linkDepth[l]` the step link `l`
 * belongs to, `steps[d]` the thoughts first reached at step `d`. Links whose
 * `linkVisible` is 0 are not followed.
 */
export function ancestry(model, start, linkVisible = null, maxDepth = Infinity) {
  const depth = new Int16Array(model.count).fill(-1);
  const linkDepth = new Int16Array(model.links.count).fill(-1);
  const steps = [[start]];
  depth[start] = 0;
  for (let d = 0; d < steps.length && d < maxDepth && d < 32000; d++) {
    const next = [];
    for (const i of steps[d]) {
      for (const link of linksAt(model.outgoing, i)) {
        if (linkVisible && !linkVisible[link]) continue;
        linkDepth[link] = d;
        const to = model.links.target[link];
        if (to >= 0 && depth[to] < 0) { depth[to] = d + 1; next.push(to); }
      }
    }
    if (next.length) steps.push(next.sort((a, b) => b - a));
  }
  return { depth, linkDepth, steps };
}

/** Thoughts per bin and lane: `bins[bin * lanes + lane]`, for the timeline. */
export function histogram(xs, lane, lanes, bins) {
  const out = new Uint32Array(bins * lanes);
  const span = xs.length ? xs[xs.length - 1] || 1 : 1;
  for (let i = 0; i < xs.length; i++) {
    out[Math.min(bins - 1, Math.floor((xs[i] / span) * bins)) * lanes + lane[i]]++;
  }
  return out;
}

/** The last thought at or before `x` in an ascending column. */
export function indexAtX(xs, x) {
  let low = 0, high = xs.length - 1;
  while (low < high) {
    const middle = (low + high + 1) >> 1;
    if (xs[middle] <= x) low = middle; else high = middle - 1;
  }
  return Math.max(0, low);
}

/** Tick spacing in thoughts: 1, 2 or 5 times a power of ten, `most` at most. */
export function tickStep(span, most) {
  const raw = Math.max(1, span / Math.max(1, most));
  const power = 10 ** Math.floor(Math.log10(raw));
  return power * [1, 2, 5, 10].find(m => m * power >= raw);
}
