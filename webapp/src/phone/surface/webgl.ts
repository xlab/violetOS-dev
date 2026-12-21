import type {OpenSurface} from './surface';

const VERTEX = `#version 300 es
uniform vec2 size;
out vec2 texel;
void main() {
  vec2 uv = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
  texel = uv * size;
  gl_Position = vec4(uv * vec2(2, -2) + vec2(-1, 1), 0, 1);
}`;

const FRAGMENT = `#version 300 es
precision highp float;
precision highp sampler2D;
uniform sampler2D picture;
in vec2 texel;
out vec4 color;
void main() {
  vec2 covered = max(abs(vec2(dFdx(texel.x), dFdy(texel.y))), vec2(1));
  vec2 low = texel - covered / 2.0, high = texel + covered / 2.0;
  ivec2 first = ivec2(floor(low)), last = ivec2(ceil(high)) - 1, edge = textureSize(picture, 0) - 1;
  vec3 sum = vec3(0);
  for (int y = first.y; y <= last.y; y++) {
    float tall = min(float(y + 1), high.y) - max(float(y), low.y);
    for (int x = first.x; x <= last.x; x++) {
      float wide = min(float(x + 1), high.x) - max(float(x), low.x);
      sum += wide * tall * texelFetch(picture, clamp(ivec2(x, y), ivec2(0), edge), 0).bgr;
    }
  }
  color = vec4(sum / (covered.x * covered.y), 1);
}`;

export const openWebGl: OpenSurface = async (canvas, {width, height, stride}, onLost) => {
  const gl = canvas.getContext('webgl2', {alpha: false, antialias: false, depth: false});
  const program = gl?.createProgram();
  if (!gl || !program) return null;
  for (const [type, source] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]] as const) {
    const shader = gl.createShader(type)!;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
  gl.useProgram(program);
  gl.uniform2f(gl.getUniformLocation(program, 'size'), width, height);
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, width, height);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.pixelStorei(gl.UNPACK_ROW_LENGTH, stride / 4);
  canvas.addEventListener('webglcontextlost', onLost, {once: true});

  return {
    upload(pixels, y0, y1) {
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, y0, width, y1 - y0, gl.RGBA, gl.UNSIGNED_BYTE, pixels, y0 * stride);
    },
    draw() {
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    },
    close() {
      canvas.removeEventListener('webglcontextlost', onLost);
      gl.getExtension('WEBGL_lose_context')?.loseContext();
    },
  };
};
