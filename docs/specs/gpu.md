# The phone's graphics chip

> **Work in progress, not in any release.** Stopped on 2026-12-28. The phone's half is the branch `wip/gpu` of `xlab/VioletOS`, the page's half
> is `wip/gpu` here. What exists: this document; in VioletOS the device page, the graphics memory and the constants of section 4, and most of the
> apps' library (`apps/lib/violet/src/gpu`); here the start of the worker (`webapp/src/gpu`), the machine's device and the transparent rectangle in the
> phone's picture. What is missing: the service's driver (`services/gpu/virt.rs`), `/dev/violet/gpu` in the runtime (`runtime/open/gl.rs`), the worker's
> commands and stream, a demonstration app, all joint tests. Nothing here has run yet.

An app sends shaders (GLSL ES 3.00) and lists of draw calls. A worker of the page carries them out with WebGL 2. The picture stays on the host's
chip: it lies behind the phone's screen, and shows where the app leaves its own pixels transparent. A frame therefore costs the phone a few
hundred bytes, whatever its size.

```
app            violet::gpu            builds a stream of calls
Open Runtime   /dev/violet/gpu        copies it into shared graphics memory, decides whose picture shows
GPU service    services/gpu/virt.rs   the only one that touches the device: a virtio-gpu driver
TinyARM        hostN, slot 16         the transport (vendor/tinyarm/docs/VIRT.md)
page           gpu worker             virtio-gpu, WebGL 2 on an OffscreenCanvas behind the phone's canvas
```

Without a graphics chip (`?gpu=0`, a browser without WebGL 2, QEMU, the native TinyARM) the device is absent, `/dev/violet/gpu` does not
exist, and an app draws on the CPU as before. Nothing else may change then.

All numbers are little-endian. All words are u32 unless noted.

## 1. Machine

- `host0`: `device_id` 16, `features` `0x10000011` (VIRGL, CONTEXT_INIT, INDIRECT_DESC), 2 queues, **slot 16** (`0x0a002000`). Only when the
  image's `manifest.json` has `"gpu_slot": 16` and the worker could open WebGL 2.
- The random generator moves from slot 16 to **slot 9** (`0x0a001200`, in Radio's own page) when the manifest has `gpu_slot`. An image without
  it keeps slot 16.
- Config space: 0 `events_read`, 4 `events_clear`, 8 `num_scanouts` = 0, 12 `num_capsets` = 1; private from 16 on: `pixels_w`, `pixels_h`
  (the phone's picture in the host's pixels, at least 720 x 1600 is not promised), `hz`. The page changes them when the panel changes its size.
- Graphics memory: `0x5a000000`, 2 MiB, of the GPU service alone (rings, requests, answers). `0x5b000000`, 16 MiB, shared by the GPU service
  and the Open Runtime: 0..4 MiB streams, 4 MiB.. captures. Both cached: the page reads the same memory. The Open Runtime has the shared
  part at the address `0x19000000` (`sys::GPU_SHARED`), mapped whenever GET_PARAM answers "1LGV".
- No interrupt. The service looks at the used ring when it is asked.

## 2. virtio-gpu

Queue 0 (control) only. A request is one chain: what is read, then what is written. The header of both (24 bytes): `type`, `flags`
(1 = FENCE), `fence_id` u64, `ctx_id`, 4 bytes 0. An answer repeats flags, fence and context.

| type | request after the header | answer |
| --- | --- | --- |
| `0x0108` GET_CAPSET_INFO | index, 0 | `0x1102`: capset id, version, size, 0 |
| `0x0109` GET_CAPSET | id, version | `0x1103`: the capset |
| `0x0200` CTX_CREATE | name length, capset id, name [64] | `0x1100` |
| `0x0201` CTX_DESTROY | | `0x1100` |
| `0x0207` SUBMIT_3D | bytes, 0, then the stream (its own descriptor) | `0x1100` |
| `0x0f01` SCENE | x i32, y i32, w, h | `0x1100` |
| `0x0f02` CAPTURE | w, h | `0x1f02`, then w * h * 4 bytes, `0xAARRGGBB` words, top row first |

- Errors: `0x1200` the stream was wrong: this context is dead. `0x1204` there is no such context: also after the browser took the chip away,
  when all contexts are gone.
- **Answers come in the order of the requests.** With FENCE an answer comes when the chip has finished the work, and when the programs made in
  it are compiled. Without, once it is carried out.
- SCENE says whose picture shows and where, in the phone's pixels (720 x 1600). Context 0: nobody's. The picture of a context that is not shown
  is kept.
- CAPTURE scales the context's picture to w x h. Alpha is 255.

The capset, id 42, version 1, 16 words: version (1), features, largest texture, most array layers, texture units, vertex uniform vectors,
fragment uniform vectors, most samples, most draw buffers, largest uniform block in bytes, MiB a context may have (256), 0...
Features: 1 float colour targets, 2 linear filter of 32-bit floats, 4 half-float colour targets, 8 anisotropic filter.

## 3. The stream

Commands one after the other: `op`, `n`, then n words. Bytes are padded with zeros to a word. Enums are the numbers of OpenGL ES 3.0.
Floats are f32 bits. Ids are chosen by the app, 1 to 65535, for each kind of its own.

**Objects stay, state does not.** Every submission begins with the state of a new WebGL context (viewport: the whole picture), target 0, no
program, no bindings, `UNPACK_ALIGNMENT` 1. The scissor test is off, and so on. The contents of the picture stay.

| op | | words |
| --- | --- | --- |
| 1 | BUFFER_NEW | id, target (`0x8892` ARRAY, `0x8893` ELEMENT, `0x8a11` UNIFORM), bytes, usage, [data] |
| 2 | BUFFER_WRITE | id, offset, length, data |
| 3 | TEXTURE_NEW | id, target (`0x0de1` 2D, `0x8c1a` 2D_ARRAY, `0x806f` 3D, `0x8513` CUBE), levels, internal format, w, h, depth (1 if none) |
| 4 | TEXTURE_WRITE | id, level, x, y, z (layer or face), w, h, d, format, type, length, data (rows without gaps) |
| 5 | TEXTURE_PARAM | id, name, value i32 |
| 6 | TEXTURE_MIPMAP | id |
| 7 | RENDERBUFFER_NEW | id, samples, internal format, w, h |
| 8 | FRAMEBUFFER_NEW | id, count, then for each: attachment, kind (2 texture, 3 renderbuffer), id, level, layer or face |
| 9 | PROGRAM_NEW | id, length of the vertex shader, of the fragment shader, of the names, then the three texts, each padded |
| 10 | DELETE | kind (1 buffer, 2 texture, 3 renderbuffer, 4 framebuffer, 5 program), id |
| 20 | TARGET | framebuffer, 0 is the picture |
| 21 | VIEWPORT | x i32, y i32, w, h |
| 22 | SCISSOR | x i32, y i32, w, h (and turns the test on) |
| 23 | ENABLE | capability, 0 or 1 |
| 24 | BLEND | source RGB, destination RGB, source A, destination A, equation RGB, equation A (and turns it on) |
| 25 | BLEND_COLOR | 4 f32 |
| 26 | COLOR_MASK | bits: 1 R, 2 G, 4 B, 8 A |
| 27 | DEPTH | function, write 0 or 1 (and turns the test on) |
| 28 | STENCIL | face, function, reference, mask, fail, depth fail, pass, write mask (and turns the test on) |
| 29 | CULL | face, front (and turns it on) |
| 30 | POLYGON_OFFSET | factor f32, units f32 (and turns it on) |
| 31 | CLEAR | mask, r, g, b, a f32, depth f32, stencil |
| 32 | PROGRAM | id |
| 33 | UNIFORM | index, type, count, data. Types: 1 to 4 float..vec4, 5 to 8 int..ivec4, 9 to 12 uint..uvec4, 13 mat2, 14 mat3, 15 mat4 |
| 34 | TEXTURE | unit, id (0: none) |
| 35 | UNIFORM_BUFFER | binding, buffer, offset, bytes |
| 36 | ATTRIBUTE | index, buffer, size, type, normalized, integer, stride, offset, divisor |
| 37 | INDICES | buffer |
| 38 | DRAW | mode, first, count, instances |
| 39 | DRAW_INDEXED | mode, count, type, offset, instances |
| 40 | BLIT | from, to (framebuffers), 4 i32 source, 4 i32 destination, mask, filter |
| 41 | DRAW_BUFFERS | count, values (of the current target) |
| 42 | FLUSH | the chip begins |
| 50 | SCREEN | w, h: makes the picture, or another size of it. It is then transparent black |
| 51 | PRESENT | the picture is finished: show it |

- The names of a program are lines: `u NAME` a uniform (its index is the number among the `u` lines, from 0), `a NAME` an attribute (its number
  among the `a` lines is its location), `b NAME` a uniform block (its number among the `b` lines is its binding). A name the shader does not use
  is not an error: what is set there is ignored.
- The picture has GL's direction: row 0 is the bottom one. It is shown as a WebGL canvas would be, opaque.
- A wrong op, id, size or length, more than the memory of a context, or a shader that does not compile kills the context (error `0x1200`); the
  page's console says why. What WebGL itself refuses (`getError`) is only told there.
- A submission has at most 1 MiB. `violet::gpu` splits longer uploads.

## 4. The GPU service

`Message` (runtime to service, badge of the Open Runtime only). None of these waits for the page.

| op | | answer |
| --- | --- | --- |
| `0x40` GL_INFO | | OK; the first 64 bytes of the 64 KiB window: the capset; then `pixels_w`, `pixels_h`, `hz` |
| `0x41` GL_CTX_NEW | | OK, key = context |
| `0x42` GL_CTX_DROP | key = context | OK |
| `0x43` GL_STREAM | key = context, value = offset in the shared memory, arg = bytes | OK, key = fence; BUSY: later |
| `0x44` GL_POLL | key = context | OK, key = the last fence that is done, value = state (0 good, 1 lost, 2 broken) |
| `0x45` GL_SCENE | key = context or 0; data: x, y, w, h | OK; BUSY: later |
| `0x46` GL_CAPTURE | key = context, value = offset in the shared memory, arg = w << 16 \| h | OK, key = fence; BUSY: later |

An offset and the bytes of a stream are multiples of 4. A side of a capture has at most 4096 pixels. At most 32 contexts live at the same
time: one more is BUSY. Any other answer is a refusal, and asking again does not help: INVALID is a wrong context, place or size, OFFLINE a
context that is lost or broken (GL_POLL says which), or no chip.

Fences are one ascending u32 for all contexts. `GET_PARAM(MSM_PARAM_CHIP_ID)` answers `0x5647_4c31` ("1LGV") here, so the runtime knows which
kind of chip there is; the DRM node of the handsets' Adreno is not offered then.

## 5. /dev/violet/gpu

Every open file is a context. Closing it drops everything.

| ioctl | struct (all u32 unless noted) |
| --- | --- |
| `0x56c0` INFO | out: 24 words: the capset's 16, `pixels_w`, `pixels_h`, `hz`, 0... |
| `0x56c1` SUBMIT | in: `ptr` u64, `len`, `flags` 0; out at 16: `fence`, 0. `EAGAIN`: too much is under way, try again in a millisecond. `EIO`: the context is lost or broken |
| `0x56c2` POLL | out: `done`, `state` (as GL_POLL), `pixels_w`, `pixels_h` |
| `0x56c3` LAYER | in: x i32, y i32, w, h, visible. Where the picture shows, in the phone's pixels |

- The picture shows only while its app is what one sees: in front, focused, no movement under way. The runtime sends SCENE when that changes.
- **Transparent pixels.** While a layer shows, the page takes the alpha of the phone's screen inside the layer's rectangle: a pixel of the app
  with alpha 0 lets the picture through (its colour is what one sees when there is none, so it should be the ground's), one in between is
  mixed (premultiplied). Outside, and whenever no layer shows, the phone's screen is opaque whatever its alpha is.
- Before the picture disappears behind a movement, the runtime takes a CAPTURE of it and draws that where the app's pixels have alpha 0.
  It never waits for it: until it is there the ground's colour is drawn.
- What the app draws and the picture's place change at different times, a frame apart. An app that moves the edge lets the picture reach a
  little under its own opaque pixels.

## 6. The page

- `gpu worker`: `open` before the machine starts (a browser that cannot: no device, the phone starts without), `start` with the memory and the
  record. `failIfMajorPerformanceCaveat`: a browser that would draw this in software has no graphics chip.
- One canvas, as large as the phone's picture in the host's pixels, behind the phone's own. Hidden while no layer shows.
- The worker tells the page's drawing in shared memory (8 words, i32): 0 a counter that rises at every change, 1 visible, 2 to 5 x, y, w, h,
  6 pictures shown, 7 0.
- `?gpu=0` turns it off. `?gpu=stats` writes a line per second to the console: pictures, time to carry out, time until the chip was done.
