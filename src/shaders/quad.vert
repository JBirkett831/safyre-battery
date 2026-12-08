#version 300 es
// One quad covering the window; the fragment shader does the rest.
precision highp float;

in vec2 corner;

void main() {
    gl_Position = vec4(corner, 0.0, 1.0);
}
