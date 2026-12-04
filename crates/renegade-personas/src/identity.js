// Identity layer 2 (docs/specs/personas.md, "How it is implemented"; D46): what a page's own
// scripts could read of the machine, answered with the persona's values for this site. Runs
// first in every frame (the renderer hook) and every worker (DevTools, or prepended to a shared
// worker's script), before anything of the page's.
//
// An expression: a function of `v`, the values the app worked out for this persona and the
// tab's site (never the seed): `noise`, a 32-bit number the read-backs are perturbed with;
// `gpu`, the graphics card told (`vendor`, `renderer`, `webgpuVendor`, `architecture`) or
// null; `place`, the character's home, which device labels are named after; `cores`, the core
// count, for shared workers only (the engine's override reaches every other context).
//
// Rules it keeps (rule 8): it changes what identifiers report, never what an API can do; it
// adds no work to drawing, only to read-backs and info queries. Every function it replaces
// says it is native, with the name and length of the one it replaces, and nothing it defines
// is reachable from the page.
//
// What a secure context alone has (WebGPU, the battery, local fonts, media devices) does not
// exist yet when the renderer hook runs this: Chromium adds it to the context right after. So
// in a frame those are patched again when the page's parser first adds to the document (its
// observer's callback runs in the microtask checkpoint before each of the page's scripts), or
// in a microtask (a frame made while a script runs); all their answers come through promises.
// A worker gets this script once its first script is about to run, when all of it is there.
(v) => {
  'use strict';
  const G = globalThis;
  const { apply } = Reflect;
  const { defineProperty, getOwnPropertyDescriptor } = Object;
  const imul = Math.imul;
  const U8 = Uint8Array;
  const [Promise0, Denied] = [Promise, G.DOMException];
  const reject = Promise.reject;
  // WeakMap and WeakSet, through methods taken now: the page may replace the prototypes' later.
  const weak = (Kind) => {
    const o = new Kind(), P = Kind.prototype;
    const [has, get, add] = [P.has, P.get, P.set || P.add];
    return { has: (k) => apply(has, o, [k]), get: (k) => apply(get, o, [k]), add: (k, x) => apply(add, o, [k, x]) };
  };

  // Native-looking functions: `toString` answers for ours what it answers for theirs.
  const originals = weak(WeakMap);
  const fnToString = Function.prototype.toString;
  const toString = { toString() { return apply(fnToString, originals.has(this) ? originals.get(this) : this, []); } }.toString;
  originals.add(toString, fnToString);
  defineProperty(Function.prototype, 'toString', { ...getOwnPropertyDescriptor(Function.prototype, 'toString'), value: toString });

  // Replaces the method `name` of `proto` by what `wrap` makes of it, once.
  const method = (proto, name, wrap) => {
    const d = proto && getOwnPropertyDescriptor(proto, name);
    if (!d || typeof d.value !== 'function' || originals.has(d.value)) return;
    const f = wrap(d.value);
    defineProperty(f, 'length', { value: d.value.length });
    originals.add(f, d.value);
    defineProperty(proto, name, { ...d, value: f });
  };
  // Replaces the getter `name` of `proto`: `answer(real value, this)`. The real getter runs
  // first, so a wrong `this` fails as it would have.
  const getter = (proto, name, answer) => {
    const d = proto && getOwnPropertyDescriptor(proto, name);
    if (!d || !d.get || originals.has(d.get)) return;
    const real = d.get;
    const f = getOwnPropertyDescriptor({ get [name]() { return answer(apply(real, this, []), this); } }, name).get;
    originals.add(f, real);
    defineProperty(proto, name, { ...d, get: f });
  };
  const realGetter = (proto, name) => proto && getOwnPropertyDescriptor(proto, name)?.get;

  // The same answer for the same `i` on this site, another on another site.
  const hash = (i) => {
    let x = (v.noise ^ imul(i, 0x9e3779b1)) >>> 0;
    x = imul(x ^ (x >>> 16), 0x85ebca6b);
    x = imul(x ^ (x >>> 13), 0xc2b2ae35);
    return (x ^ (x >>> 16)) >>> 0;
  };

  // RGBA pixels read back, `w` wide, from (`x0`, `y0`) of a surface `stride` pixels wide: the
  // lowest bit of one colour of about one opaque pixel in 32 flips, chosen by the pixel's place
  // on the surface. The same pixels every time, so a read-back is stable; a pixel read, written
  // back and read again comes back as it was; transparent pixels stay as they are.
  const pixels = (data, w, x0 = 0, y0 = 0, stride = w, count = data.length >>> 2) => {
    for (let k = 0; k < count; k++) {
      const p = k << 2;
      if (data[p + 3] !== 255) continue;
      const h = hash((y0 + ((k / w) | 0)) * stride + x0 + (k % w));
      if ((h & 31) === 0) data[p + ((h >>> 5) % 3)] ^= 1;
    }
  };

  // Canvas read-backs.
  const C2D = G.CanvasRenderingContext2D?.prototype;
  const O2D = G.OffscreenCanvasRenderingContext2D?.prototype;
  const HTMLCanvas = G.HTMLCanvasElement?.prototype;
  const Offscreen = G.OffscreenCanvas;
  const real2d = (P) => P && { draw: P.drawImage, get: P.getImageData, put: P.putImageData };
  const [c2d, o2d] = [real2d(C2D), real2d(O2D)];
  const canvasOf = [realGetter(C2D, 'canvas'), realGetter(O2D, 'canvas')];
  const width = { html: realGetter(HTMLCanvas, 'width'), off: realGetter(Offscreen?.prototype, 'width') };
  const height = { html: realGetter(HTMLCanvas, 'height'), off: realGetter(Offscreen?.prototype, 'height') };
  const htmlContext = HTMLCanvas?.getContext, offContext = Offscreen?.prototype.getContext;
  const doc = G.document, createElement = G.Document?.prototype.createElement;
  const setWidth = HTMLCanvas && getOwnPropertyDescriptor(HTMLCanvas, 'width').set;
  const setHeight = HTMLCanvas && getOwnPropertyDescriptor(HTMLCanvas, 'height').set;
  const surfaceWidth = (canvas) => {
    if (HTMLCanvas && canvas instanceof G.HTMLCanvasElement) return apply(width.html, canvas, []);
    return apply(width.off, canvas, []);
  };

  [[C2D, 0], [O2D, 1]].forEach(([P, i]) => method(P, 'getImageData', (real) => ({
    getImageData(sx, sy) {
      const image = apply(real, this, arguments);
      pixels(image.data, image.width, sx | 0, sy | 0, surfaceWidth(apply(canvasOf[i], this, [])));
      return image;
    },
  }).getImageData));

  // `canvas` (`w` by `h`) drawn on the fresh surface `out` with `ops`, perturbed.
  const copy = (canvas, w, h, out, context, ops) => {
    const x = apply(context, out, ['2d']);
    apply(ops.draw, x, [canvas, 0, 0]);
    const image = apply(ops.get, x, [0, 0, w, h]);
    pixels(image.data, w);
    apply(ops.put, x, [image, 0, 0]);
    return out;
  };
  const htmlCopy = (canvas) => {
    const [w, h] = [apply(width.html, canvas, []), apply(height.html, canvas, [])];
    if (!w || !h) return canvas;
    const out = apply(createElement, doc, ['canvas']);
    apply(setWidth, out, [w]);
    apply(setHeight, out, [h]);
    return copy(canvas, w, h, out, htmlContext, c2d);
  };
  const offCopy = (canvas) => {
    const [w, h] = [apply(width.off, canvas, []), apply(height.off, canvas, [])];
    if (!w || !h) return canvas;
    return copy(canvas, w, h, new Offscreen(w, h), offContext, o2d);
  };
  // An export of the copy; where no copy can be made (a tainted canvas, a detached one), the
  // real export, which fails as it would have.
  const exported = (real, self, args, copier) => {
    let from = self;
    try { from = copier(self); } catch { from = self; }
    return apply(real, from, args);
  };
  if (HTMLCanvas && doc && c2d) {
    method(HTMLCanvas, 'toDataURL', (real) => ({ toDataURL() { return exported(real, this, arguments, htmlCopy); } }).toDataURL);
    method(HTMLCanvas, 'toBlob', (real) => ({ toBlob() { return exported(real, this, arguments, htmlCopy); } }).toBlob);
  }
  if (Offscreen && o2d) {
    method(Offscreen.prototype, 'convertToBlob', (real) => ({ convertToBlob() { return exported(real, this, arguments, offCopy); } }).convertToBlob);
  }

  // WebGL: the graphics card's names, and pixels read back from what the page drew to show
  // (the default drawing buffer). A framebuffer object's pixels are left alone: pages compute
  // with them (GPU picking reads an object's id back from one pixel under the pointer).
  // The binding read is FRAMEBUFFER_BINDING in WebGL 1, READ_FRAMEBUFFER_BINDING in WebGL 2.
  for (const [P, binding] of [[G.WebGLRenderingContext?.prototype, 0x8ca6], [G.WebGL2RenderingContext?.prototype, 0x8caa]]) {
    const bufferWidth = realGetter(P, 'drawingBufferWidth');
    const realGetParameter = P?.getParameter;
    if (v.gpu) {
      method(P, 'getParameter', (real) => ({
        getParameter(name) {
          const r = apply(real, this, arguments);
          if (typeof r !== 'string') return r;
          if (name === 0x9245) return v.gpu.vendor; // UNMASKED_VENDOR_WEBGL
          if (name === 0x9246) return v.gpu.renderer; // UNMASKED_RENDERER_WEBGL
          return r;
        },
      }).getParameter);
    }
    method(P, 'readPixels', (real) => ({
      readPixels(x, y, w, h, format, type, out) {
        const r = apply(real, this, arguments);
        // RGBA, UNSIGNED_BYTE, into an array (not a pixel buffer, not at an offset), from the
        // default drawing buffer.
        if (arguments.length === 7 && format === 0x1908 && type === 0x1401 && out instanceof U8
          && apply(realGetParameter, this, [binding]) === null) {
          pixels(out, w, x, y, apply(bufferWidth, this, []), Math.min(w * h, out.length >>> 2));
        }
        return r;
      },
    }).readPixels);
  }

  // Network: constant, ordinary values.
  const Network = G.NetworkInformation?.prototype;
  getter(Network, 'effectiveType', () => '4g');
  getter(Network, 'rtt', () => 50);
  getter(Network, 'downlink', () => 10);

  // What a secure context adds after this runs: now if it is there, and again in a microtask.
  const late = () => {
    // WebGPU: a generic vendor and architecture; features and limits stay what they are.
    if (v.gpu) {
      const A = G.GPUAdapterInfo?.prototype;
      getter(A, 'vendor', () => v.gpu.webgpuVendor);
      getter(A, 'architecture', () => v.gpu.architecture);
      getter(A, 'device', () => '');
      getter(A, 'description', () => '');
    }

    // Battery: constant, ordinary values.
    const Battery = G.BatteryManager?.prototype;
    getter(Battery, 'charging', () => true);
    getter(Battery, 'chargingTime', () => 0);
    getter(Battery, 'dischargingTime', () => Infinity);
    getter(Battery, 'level', () => 1);

    // Fonts: enumerating them is refused, as if the user had said no.
    method(G, 'queryLocalFonts', () => ({
      queryLocalFonts() { return apply(reject, Promise0, [new Denied('Permission denied.', 'NotAllowedError')]); },
    }).queryLocalFonts);

    // Audio: samples read back move by about a millionth (-120 dB), each channel once.
    const B = G.AudioBuffer?.prototype;
    if (B) {
      const touched = weak(WeakSet);
      const samples = (data) => {
        if (touched.has(data)) return;
        touched.add(data);
        for (let i = 0; i < data.length; i++) {
          const h = hash(i);
          if ((h & 15) === 0 && data[i] !== 0) data[i] *= h & 16 ? 1.000001 : 0.999999;
        }
      };
      const getChannelData = B.getChannelData;
      method(B, 'getChannelData', (real) => ({
        getChannelData() {
          const data = apply(real, this, arguments);
          samples(data);
          return data;
        },
      }).getChannelData);
      method(B, 'copyFromChannel', (real) => ({
        copyFromChannel(destination, channel) {
          try { samples(apply(getChannelData, this, [channel])); } catch { /* the real call says why */ }
          return apply(real, this, arguments);
        },
      }).copyFromChannel);
    }

    // Camera, microphone and speaker labels, once the page may see them: named after the
    // character's home, numbered by kind in the order the page meets them.
    if (v.place) {
      const nouns = { audioinput: 'microphone', videoinput: 'camera', audiooutput: 'speakers' };
      const named = Object.create(null), counts = Object.create(null);
      const fiction = (kind, id) => {
        const noun = nouns[kind];
        if (!noun) return null;
        const base = `${v.place} ${noun}`;
        if (id === 'default') return `Default - ${base}`;
        if (id === 'communications') return `Communications - ${base}`;
        const key = `${kind}\n${id}`;
        if (!(key in named)) {
          counts[kind] = (counts[kind] || 0) + 1;
          named[key] = counts[kind] > 1 ? `${base} ${counts[kind]}` : base;
        }
        return named[key];
      };
      const M = G.MediaDeviceInfo?.prototype;
      const kindOf = realGetter(M, 'kind'), idOf = realGetter(M, 'deviceId');
      getter(M, 'label', (label, self) => (label === '' ? label : fiction(apply(kindOf, self, []), apply(idOf, self, [])) ?? label));
      method(M, 'toJSON', (real) => ({
        toJSON() {
          const o = apply(real, this, arguments);
          if (o.label) o.label = fiction(o.kind, o.deviceId) ?? o.label;
          return o;
        },
      }).toJSON);
      const T = G.MediaStreamTrack?.prototype;
      const settings = T?.getSettings, trackKind = realGetter(T, 'kind');
      getter(T, 'label', (label, self) => {
        if (label === '') return label;
        const s = apply(settings, self, []);
        if (s.displaySurface || !s.deviceId) return label; // a screen, a window, a tab
        return fiction(apply(trackKind, self, []) === 'audio' ? 'audioinput' : 'videoinput', s.deviceId) ?? label;
      });
    }

    // A shared worker's core count: no engine override reaches it (D41).
    const SharedScope = G.SharedWorkerGlobalScope;
    if (v.cores && typeof SharedScope === 'function' && G instanceof SharedScope) {
      getter(G.WorkerNavigator?.prototype, 'hardwareConcurrency', () => v.cores);
    }
  };
  late();
  Promise.resolve().then(late);
  const doc0 = G.document, Observer = G.MutationObserver;
  if (doc0 && Observer) {
    const { observe, disconnect } = Observer.prototype;
    const o = new Observer(() => {
      late();
      apply(disconnect, o, []);
    });
    apply(observe, o, [doc0, { childList: true, subtree: true }]);
  }
}
