#version 300 es
// The drop: a circle of clear water (colourless: alpha and greys only) with
// the percent written in the middle. Output is premultiplied; outside the
// circle it is fully transparent.
precision highp float;

uniform vec2 size;          // window, physical pixels
uniform float h[64];        // surface heights: unit circle, -1 bottom, +1 top
uniform int mode;           // 0: heights; -1: empty; 1: full
uniform vec3 bubbles[12];   // x, y, radius (unit circle, +y up)
uniform int n_bubbles;
uniform sampler2D text;     // white text, coverage in alpha
uniform vec4 text_rect;     // left, top (pixels from the top left), w, h

out vec4 frag;

float surface(float x) {
    float f = clamp((x + 1.0) * 0.5 * 63.0, 0.0, 63.0);
    int i = int(min(floor(f), 62.0));
    return mix(h[i], h[i + 1], f - float(i));
}

// Text coverage at `q` (pixels from the top left).
float ink(vec2 q) {
    vec2 uv = (q - text_rect.xy) / text_rect.zw;
    if (any(lessThan(uv, vec2(0.0))) || any(greaterThan(uv, vec2(1.0)))) {
        return 0.0;
    }
    return texture(text, uv).a;
}

vec4 over(vec4 top, vec4 under) {
    return top + under * (1.0 - top.a);
}

vec4 grey(float g, float a) {
    return vec4(vec3(g) * a, a);
}

void main() {
    float r = min(size.x, size.y) * 0.5;
    float px = 1.0 / r;                       // one pixel in circle units
    vec2 p = (gl_FragCoord.xy - size * 0.5) / r;
    float d = length(p);
    float inside = clamp((1.0 - d) / px + 0.5, 0.0, 1.0);
    if (inside <= 0.0) {
        frag = vec4(0.0);
        return;
    }
    vec2 q = vec2(gl_FragCoord.x, size.y - gl_FragCoord.y);

    float s = mode < 0 ? -3.0 : (mode > 0 ? 3.0 : surface(p.x));
    float slope = mode == 0
        ? (surface(p.x + 0.03) - surface(p.x - 0.03)) / 0.06
        : 0.0;
    // Distance below the surface, measured across the (tilted) line.
    float below = (s - p.y) / sqrt(1.0 + slope * slope);
    float wet = clamp(below / px + 0.5, 0.0, 1.0);

    vec4 col = vec4(0.0);
    if (wet > 0.0) {
        float bottom = -sqrt(max(1.0 - p.x * p.x, 0.0));
        float t = clamp((s - p.y) / max(s - bottom, 0.1), 0.0, 1.0);
        // The glass body: faintly grey, a little deeper toward the bottom
        // and toward the wall, where the eye looks through more water.
        float a = mix(0.04, 0.12, t) + 0.16 * smoothstep(0.80, 1.0, d);
        vec4 water = grey(0.25, a);
        // Light caught just under the surface.
        water = over(grey(1.0, 0.30 * exp(-max(below, 0.0) / 0.08)), water);
        // A curved highlight along the lower left wall.
        vec2 dir = normalize(vec2(-0.55, -0.83));
        float band = smoothstep(0.74, 0.84, d) * smoothstep(0.95, 0.87, d);
        float facing = pow(max(dot(p / max(d, 1e-3), dir), 0.0), 6.0);
        water = over(grey(1.0, 0.75 * band * facing), water);
        // A soft spot of light on the right.
        float spot = exp(-dot(p - vec2(0.42, -0.45), p - vec2(0.42, -0.45)) / 0.02);
        water = over(grey(1.0, 0.35 * spot), water);
        // Bubbles: a thin grey ring, a clear middle, a bright fleck.
        for (int i = 0; i < 12; i++) {
            if (i >= n_bubbles) {
                break;
            }
            vec3 b = bubbles[i];
            float e = length(p - b.xy) - b.z;
            float ring = clamp(1.0 - abs(e) / (1.2 * px), 0.0, 1.0);
            float fill = clamp(-e / px, 0.0, 1.0);
            float fleck = clamp(1.0 - (length(p - b.xy - vec2(-0.35, 0.35) * b.z)
                                       - 0.28 * b.z) / px, 0.0, 1.0);
            water = over(grey(1.0, 0.9 * fleck), over(grey(0.2, 0.45 * ring),
                         over(grey(1.0, 0.18 * fill), water)));
        }
        col = water * wet;
    }
    if (mode == 0) {
        // The surface: a bright line over a thin darker meniscus.
        float on = (s - p.y) / sqrt(1.0 + slope * slope);
        float bright = clamp(1.0 - abs(on) / (1.1 * px), 0.0, 1.0);
        float dark = clamp(1.0 - abs(on - 1.8 * px) / (1.0 * px), 0.0, 1.0);
        col = over(grey(1.0, 0.95 * bright), over(grey(0.15, 0.40 * dark), col));
    }

    // The percent, white over a soft dark shadow; under water it is seen
    // through the surface, shifted a little.
    vec2 tq = q + wet * vec2(slope * 0.04, 0.03) * r;
    float k = r / 110.0;
    float shade = 0.0;
    for (int y = -2; y <= 2; y++) {
        for (int x = -2; x <= 2; x++) {
            float wgt = exp(-float(x * x + y * y) / 4.0);
            shade += wgt * ink(tq + vec2(0.5, 1.5) * k + vec2(x, y) * 1.0 * k);
        }
    }
    shade /= 9.9;
    vec4 txt = over(grey(1.0, ink(tq)), grey(0.0, min(1.0, 0.9 * shade)));
    col = over(txt, col);

    frag = col * inside;
}
