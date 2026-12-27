/**
 * The orb's shaders: GLSL ES 3.00, raw WebGL2, nothing fetched and no texture. All noise is
 * computed in the shader from an integer hash.
 *
 * The fragment shader works in CSS pixels measured from the orb's centre, y pointing down, so
 * the numbers in it are sizes on screen. It paints, back to front:
 *
 *   shade   darkness without light: the contact shadow under the body
 *   glow    light in front of the desktop: the lit ceiling, the halo, ticks, rings
 *   body    a disc of dark glass with its own light inside
 *   mark    the stroke through a muted orb
 *
 * Output is premultiplied alpha with rgb <= a, always: the WebGL specification leaves anything
 * else undefined. Light therefore cannot simply be added to the desktop. It gets an alpha a
 * little above its own brightness instead, which costs nothing on a dark desktop and tints a
 * white one instead of vanishing on it.
 */

/** One triangle that covers everything; the scissor rectangle cuts it down to the orb's box. */
export const VERTEX_SHADER = `#version 300 es
const vec2 CORNERS[3] = vec2[3](vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
void main() {
  gl_Position = vec4(CORNERS[gl_VertexID], 0.0, 1.0);
}`;

export const FRAGMENT_SHADER = `#version 300 es
precision highp float;

uniform vec2 uCenter;       // the orb's centre, device px from the top-left corner
uniform float uScale;       // device px per CSS px
uniform float uHeight;      // height of the drawing buffer, device px
uniform float uDetail;      // 1: three noise evaluations a pixel at most; 0: one

uniform vec3 uTint;         // the state's colour
uniform vec3 uCompanion;    // its neighbouring hue, for depth

uniform float uRadius;      // the numbers of looks.ts, blended and moved by model.ts
uniform float uShell;
uniform float uHollow;
uniform float uPlasma;
uniform float uCore;
uniform float uRim;
uniform float uRimFocus;
uniform float uHalo;
uniform float uHaloLength;
uniform float uWash;
uniform float uGloss;

uniform float uMuted;       // how much of each state's own figure shows, 0..1
uniform float uListen;
uniform float uThink;
uniform float uSpeak;
uniform float uAct;
uniform float uConfirm;

uniform float uMic;         // sound, smoothed, 0..1
uniform vec3 uBands;

uniform vec2 uDrift;        // phases; each wraps where the shader cannot see the seam
uniform float uChurn;
uniform float uTurn;
uniform float uOrbit;
uniform vec3 uWave;
uniform float uRipple;
uniform float uTick;
uniform float uPing;
uniform float uCalm;        // 1 with reduced motion

out vec4 outColor;

const float TAU = 6.283185307179586;
const float PI = 3.141592653589793;
// Round things end here, CSS px from the centre: just short of the top edge of the screen,
// which is 64 px above the centre, so nothing is ever cut off by it.
const float REACH = 62.0;
// The lit ceiling is a strip under the top edge: this deep, and this far to either side.
const float CEILING = 28.0;
const float SPAN = 150.0;
const float TICKS = 24.0;
// Light gets this much more alpha than brightness, so that a white page shows it as a tint.
const float BODY_OF_LIGHT = 1.3;

float sq(float x) {
  return x * x;
}

float bell(float x) {
  return exp(-x * x);
}

float peak(vec3 c) {
  return max(c.r, max(c.g, c.b));
}

// Scrambles a lattice point into 32 bits. The lattice repeats every 256 cells, which is what
// lets the drift phases wrap.
uint hash(ivec2 cell) {
  uvec2 c = uvec2(cell & 255);
  uint h = (c.x | (c.y << 8)) * 0x9E3779B1u;
  h ^= h >> 15;
  h *= 0x85EBCA77u;
  h ^= h >> 13;
  h *= 0xC2B2AE3Du;
  h ^= h >> 16;
  return h;
}

float corner(ivec2 cell, vec2 away, float spin) {
  uint h = hash(cell);
  // Every lattice point turns at a whole-numbered rate of its own (-2, -1, 1 or 2), so the
  // field churns unevenly and spin can still wrap at TAU.
  float rate = (1.0 + float(h & 1u)) * (1.0 - 2.0 * float((h >> 1) & 1u));
  float angle = float(h >> 8) * (TAU / 16777216.0) + spin * rate;
  return dot(vec2(cos(angle), sin(angle)), away);
}

// Gradient noise whose gradients turn with spin: the pattern churns in place instead of only
// sliding past. Roughly -1..1. This is the "noise evaluation" the budget counts.
float flow(vec2 at, float spin) {
  vec2 base = floor(at);
  vec2 f = at - base;
  ivec2 cell = ivec2(base);
  vec2 s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
  float n00 = corner(cell, f, spin);
  float n10 = corner(cell + ivec2(1, 0), f - vec2(1.0, 0.0), spin);
  float n01 = corner(cell + ivec2(0, 1), f - vec2(0.0, 1.0), spin);
  float n11 = corner(cell + ivec2(1, 1), f - vec2(1.0, 1.0), spin);
  return mix(mix(n00, n10, s.x), mix(n01, n11, s.x), s.y) * 1.5;
}

float segment(vec2 p, vec2 a, vec2 b) {
  vec2 ab = b - a;
  float t = clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0);
  return length(p - a - ab * t);
}

// Light going round the centre: 1 at its head (at angle head), fading behind it over about
// 1 / tail radians, with a short soft front so the head is not a hard edge.
float comet(float ang, float head, float tail) {
  float lag = mod(head - ang, TAU);
  return max(exp(-tail * lag), exp(-14.0 * (TAU - lag)));
}

// Adds light to the glow layer. cover is how much of the desktop it hides.
void shine(inout vec4 glow, vec3 rgb, float cover) {
  glow.rgb += rgb;
  glow.a = 1.0 - (1.0 - glow.a) * (1.0 - clamp(cover, 0.0, 1.0));
}

void main() {
  vec2 frag = vec2(gl_FragCoord.x, uHeight - gl_FragCoord.y);
  vec2 p = (frag - uCenter) / uScale;
  float below = frag.y / uScale;   // CSS px under the top edge
  float px = 1.0 / uScale;         // one device pixel
  float r = length(p);

  // Most of the box is neither near the orb nor under the ceiling.
  if (r > REACH && below > CEILING) {
    outColor = vec4(0.0);
    return;
  }

  float ang = atan(p.y, p.x);
  vec3 hot = mix(uTint, vec3(1.0), 0.7);

  float shade = 0.0;
  vec4 glow = vec4(0.0);
  vec3 body = vec3(0.0);
  float bodyCover = 0.0;
  vec4 mark = vec4(0.0);

  // The ceiling. The orb hangs just under the top edge of the screen and lights it the way a
  // lamp lights the ceiling it hangs from: brightest straight above, falling off sideways.
  float side = p.x / 56.0;
  float lamp = pow(1.0 + side * side, -1.5) * smoothstep(SPAN, 0.5 * SPAN, abs(p.x));
  float sheet = exp(-below / 7.0) + 0.6 * exp(-below / 1.4);
  sheet *= smoothstep(CEILING, 0.4 * CEILING, below);
  vec3 wash = mix(uTint, hot, 0.3) * (uWash * lamp * sheet);
  shine(glow, wash, BODY_OF_LIGHT * peak(wash));

  if (r <= REACH) {
    // The outline. Speaking pushes three lobes out of the circle, one per band of the voice.
    float lobes = dot(sin(vec3(2.0, 3.0, 5.0) * ang + uWave) * uBands, vec3(2.3, 1.8, 1.2));
    float R = uRadius + uSpeak * lobes;
    float d = r - R;
    float inside = smoothstep(0.7 * px, -0.7 * px, d);
    float outside = 1.0 - inside;
    float away = max(d, 0.0);
    float fade = smoothstep(REACH, REACH - 22.0, r);
    float edge = clamp(r / R, 0.0, 1.0);
    float fresnel = edge * edge * edge;

    // Noise: two evaluations inside the body, one in the glow, all three only on the rim.
    float warp = 0.0;
    float cloud = 0.0;
    float corona = 0.0;
    if (d < 1.0) {
      // The light inside turns slowly, together with the light on the edge. Thinking winds
      // it into a vortex: the middle is turned further than the edge.
      float wind = uTurn + 2.4 * uThink * sq(1.0 - edge);
      float c = cos(wind);
      float s = sin(wind);
      vec2 q = mat2(c, -s, s, c) * p / 27.0;
      if (uDetail > 0.5) warp = flow(q * 0.9 + uDrift, uChurn);
      cloud = flow(q * 1.35 + warp * vec2(1.1, -1.1) - uDrift.yx + 19.0, -uChurn);
    }
    if (d > -3.0 && uDetail > 0.5) {
      corona = flow(p / max(r, 1.0) * 1.3 + 2.0 * uDrift.yx + 7.0, uChurn);
    }

    // The body: dark glass, so the orb stays an object on a white page.
    bodyCover = uShell * (1.0 - uHollow * (1.0 - fresnel)) * inside;
    vec3 ink = vec3(0.008, 0.011, 0.022) + 0.04 * uTint;

    // Light inside it: a soft veil, and threads of light along the folds of the noise. It is
    // brighter towards the edge and towards the bottom, where a glass bead gathers it.
    float veil = smoothstep(-0.5, 0.7, warp);
    float fold = 1.0 - min(1.2 * abs(cloud), 1.0);
    float soft = fold * fold * fold;
    float thread = sq(sq(soft));
    // A thread comes and goes along its length instead of crossing the whole body.
    float shown = mix(0.2, 1.0, veil);
    float depth = mix(0.35, 1.0, fresnel) * mix(0.6, 1.0, smoothstep(-1.0, 1.0, p.y / R));
    vec3 emit = (uCompanion * (0.32 * veil) + (uTint * (0.5 * soft) + hot * (0.9 * thread)) * shown)
      * (uPlasma * depth);

    float heart = bell(r / (0.5 * R));
    emit += mix(uTint, hot, 0.6 * heart) * (uCore * heart);

    // The edge. In a glass bead its light gathers on one side; while thinking it runs round
    // the edge as two streaks.
    float facing = 0.5 + 0.5 * cos(ang - uTurn);
    float gather = mix(1.0, facing * facing, uRimFocus);
    float streaks = comet(ang, uOrbit, 1.2) + comet(ang, uOrbit + PI, 1.2);
    gather *= mix(1.0, 0.1 + 1.5 * streaks, uThink);
    float rimWidth = 0.95 + 0.7 * uThink * streaks;
    float rim = uRim * gather * (0.85 * bell((d + 1.0) / rimWidth) + 0.4 * exp(min(d, 0.0) / 3.4));

    // Muted: a stroke through the orb, and the ring gives way where the stroke crosses it.
    float reachOut = 0.7071 * (uRadius + 5.5);
    float strike = segment(p, vec2(-reachOut), vec2(reachOut));
    rim *= mix(1.0, smoothstep(3.0, 4.6, strike), uMuted);
    float stroke = smoothstep(1.25 + px, 1.25 - px, strike) * uMuted;
    mark = vec4(mix(uTint, vec3(1.0), 0.25) * (0.95 * stroke), 0.95 * stroke);

    emit += mix(uTint, hot, 0.5 * min(gather, 1.0)) * rim;

    // A sliver of reflection along the upper left, as on anything made of glass.
    float sliver = bell((r - 0.76 * R) / (0.055 * R)) * bell((mod(ang + 2.3 + PI, TAU) - PI) / 0.5);
    emit += vec3(0.85, 0.93, 1.0) * (0.6 * uGloss * sliver);

    // Listening: light reaches in from the edge, deeper the louder the voice, and carries it
    // towards the centre in rings.
    float reachIn = 3.0 + 13.0 * uMic;
    float carried = 0.5 + 0.5 * sin(0.9 * d + 4.0 * uRipple);
    float taken = exp(min(d, 0.0) / reachIn) * mix(1.0, carried, 0.65 * uMic);
    emit += mix(uTint, hot, 0.25) * (uListen * taken * (0.3 + 0.6 * uMic));

    // Thinking: a thin streak inside, going the other way.
    float inner = comet(-ang, 2.0 * uOrbit, 1.6) * bell((r - 0.5 * R) / 1.4);
    emit += mix(uTint, hot, 0.5) * (uThink * inner);

    // Acting: a lens in the middle of a dial.
    float lens = smoothstep(3.4 + px, 3.4 - px, r);
    emit += hot * (0.9 * uAct * lens) + uTint * (0.4 * uAct * bell((r - 0.56 * R) / 0.8));

    body = min(ink * bodyCover + emit * inside, vec3(1.0));
    bodyCover = clamp(max(bodyCover, peak(body)), 0.0, 1.0);

    // Around the body: the halo, strongest where the edge is brightest, and under it a
    // shadow that only a bright desktop shows.
    float halo = uHalo * (0.8 * exp(-away / 3.5) + 0.5 * exp(-away / uHaloLength));
    halo *= mix(1.0, min(gather, 1.5), 0.55) * (1.0 + 0.35 * corona) * fade * outside;
    vec3 haloLight = mix(uTint, uCompanion, 0.35) * halo;
    shine(glow, haloLight, BODY_OF_LIGHT * peak(haloLight));
    shade += 0.3 * uShell * exp(-away / 4.5) * fade * outside;

    // Acting: the dial. Its ticks are marks, not glow: they have to read on a white page.
    // One tick is lit and leaves a short trail as the light goes round.
    float dial = R + 8.5;
    float around = (ang + uTurn) / TAU * TICKS;
    float cell = floor(around);
    float across = (fract(around) - 0.5) * TAU * r / TICKS;
    float major = step(mod(cell, 6.0), 0.5);
    float halfLength = 1.9 + 1.4 * major;
    float tick = smoothstep(0.9 + px, 0.9 - px, abs(across))
      * smoothstep(halfLength + px, halfLength - px, abs(r - dial)) * uAct;
    float since = mod(uTick - cell + 1.0, TICKS);
    float lit = since < 1.0 ? smoothstep(0.0, 1.0, since) : exp(-0.5 * (since - 1.0));
    shine(glow, mix(uTint * 0.42, hot, lit) * tick, 0.92 * tick);

    // Confirm: rings leave the body and fade as they go. With reduced motion one ring stays
    // where it is and only swells and fades.
    float rings = 0.0;
    for (int k = 0; k < 2; k++) {
      float t = fract(uPing + 0.5 * float(k));
      float life = smoothstep(0.0, 0.12, t) * sq(1.0 - t);
      rings += life * bell((r - R - 3.0 - 25.0 * t) / (1.1 + 2.0 * t));
    }
    float held = (0.45 + 0.35 * sin(TAU * uPing)) * bell((r - R - 8.0) / 1.5);
    float ping = uConfirm * mix(rings, held, uCalm) * fade * outside;
    shine(glow, mix(uTint, hot, 0.15) * (0.9 * ping), 1.1 * ping);
  }

  // Stack the layers, premultiplied throughout.
  vec3 color = min(glow.rgb, vec3(1.0));
  float alpha = max(glow.a, peak(color));
  alpha = alpha + clamp(shade, 0.0, 0.6) * (1.0 - alpha);
  color = body + color * (1.0 - bodyCover);
  alpha = bodyCover + alpha * (1.0 - bodyCover);
  color = mark.rgb + color * (1.0 - mark.a);
  alpha = mark.a + alpha * (1.0 - mark.a);
  alpha = clamp(max(alpha, peak(color)), 0.0, 1.0);

  // Half a step of noise per channel hides the banding of 8 bits in the wide, dim glows. It
  // depends on the pixel alone, so a frame that is drawn twice is the same frame, and empty
  // pixels stay empty.
  uint n = hash(ivec2(gl_FragCoord.xy));
  vec4 grain = vec4(n & 255u, (n >> 8) & 255u, (n >> 16) & 255u, n >> 24) / 255.0 - 0.5;
  grain *= step(0.5 / 255.0, alpha) / 255.0;
  alpha = clamp(alpha + grain.a, 0.0, 1.0);
  color = clamp(color + grain.rgb, 0.0, 1.0);

  outColor = vec4(min(color, vec3(alpha)), alpha);
}`;

/** Uniforms that take one number; the field of the same name in `OrbFrame` feeds each. */
export const FRAME_SCALARS = [
  'radius',
  'shell',
  'hollow',
  'plasma',
  'core',
  'rim',
  'rimFocus',
  'halo',
  'haloLength',
  'wash',
  'gloss',
  'muted',
  'listen',
  'think',
  'speak',
  'act',
  'confirm',
  'mic',
  'churn',
  'turn',
  'orbit',
  'ripple',
  'tick',
  'ping',
  'calm',
] as const;

/** Uniforms that take two or three numbers. */
export const FRAME_VECTORS = ['tint', 'companion', 'bands', 'drift', 'wave'] as const;

/** `radius` -> `uRadius`. */
export function uniformName(field: string): string {
  return `u${field.charAt(0).toUpperCase()}${field.slice(1)}`;
}
