import type {OpenSurface} from './surface';

const SHADER = /* wgsl */ `
@group(0) @binding(0) var picture: texture_2d<f32>;

struct Corner {
  @builtin(position) at: vec4f,
  @location(0) texel: vec2f,
}

@vertex fn corner(@builtin(vertex_index) i: u32) -> Corner {
  let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return Corner(vec4f(uv * vec2f(2, -2) + vec2f(-1, 1), 0, 1), uv * vec2f(textureDimensions(picture)));
}

@fragment fn shade(@location(0) texel: vec2f) -> @location(0) vec4f {
  let covered = max(abs(vec2f(dpdx(texel.x), dpdy(texel.y))), vec2f(1));
  let low = texel - covered / 2;
  let high = texel + covered / 2;
  let first = vec2i(floor(low));
  let last = vec2i(ceil(high)) - 1;
  let edge = vec2i(textureDimensions(picture)) - 1;
  var sum = vec3f(0);
  for (var y = first.y; y <= last.y; y++) {
    let tall = min(f32(y + 1), high.y) - max(f32(y), low.y);
    for (var x = first.x; x <= last.x; x++) {
      let wide = min(f32(x + 1), high.x) - max(f32(x), low.x);
      sum += wide * tall * textureLoad(picture, clamp(vec2i(x, y), vec2i(0), edge), 0).rgb;
    }
  }
  return vec4f(sum / (covered.x * covered.y), 1);
}`;

export const openWebGpu: OpenSurface = async (canvas, {width, height, stride}, onLost) => {
  const adapter = await navigator.gpu?.requestAdapter({powerPreference: 'low-power'});
  const device = await adapter?.requestDevice();
  if (!device) return null;
  const context = canvas.getContext('webgpu');
  if (!context) return null;

  device.pushErrorScope('validation');
  const format = navigator.gpu.getPreferredCanvasFormat();
  context.configure({device, format, alphaMode: 'opaque'});
  const texture = device.createTexture({
    size: [width, height],
    format: 'bgra8unorm',
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
  });
  const module = device.createShaderModule({code: SHADER});
  const pipeline = device.createRenderPipeline({
    layout: 'auto',
    vertex: {module},
    fragment: {module, targets: [{format}]},
  });
  const bindings = device.createBindGroup({
    layout: pipeline.getBindGroupLayout(0),
    entries: [{binding: 0, resource: texture.createView()}],
  });
  if (await device.popErrorScope()) {
    device.destroy();
    return null;
  }
  void device.lost.then(({reason}) => {
    if (reason !== 'destroyed') onLost();
  });

  return {
    upload(pixels, y0, y1) {
      device.queue.writeTexture(
        {texture, origin: [0, y0]},
        pixels,
        {offset: y0 * stride, bytesPerRow: stride},
        [width, y1 - y0],
      );
    },
    draw() {
      const encoder = device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [{view: context.getCurrentTexture().createView(), loadOp: 'clear', storeOp: 'store'}],
      });
      pass.setPipeline(pipeline);
      pass.setBindGroup(0, bindings);
      pass.draw(3);
      pass.end();
      device.queue.submit([encoder.finish()]);
    },
    close: () => device.destroy(),
  };
};
