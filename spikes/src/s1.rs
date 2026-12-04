//! S1: a native window with one browser view, and a check that WebGPU and WebGL are
//! hardware accelerated. Visits a WebGPU sample, a WebGL page and chrome://gpu in turn,
//! prints a probe result for each and saves a screenshot to `target/shots/`.

use crate::{Pane, Spike, after, arg, cdp, cs, open_window, us};
use cef::*;
use std::cell::Cell;

const STEPS: &[&str] = &[
    "https://webgpu.github.io/webgpu-samples/?sample=rotatingCube",
    "https://get.webgl.org/",
    "chrome://gpu",
];

thread_local! {
    static STEP: Cell<usize> = const { Cell::new(0) };
}

pub fn start() {
    let url = arg("url").unwrap_or_else(|| STEPS[0].to_owned());
    open_window(
        "Renegade spike S1: window and view",
        Spike::S1,
        vec![Pane::new("s1", &url)],
    );
}

pub fn on_created(browser: &Browser) {
    cdp::attach(browser);
    let style = browser.host().map(|host| host.runtime_style());
    let chrome = style == Some(RuntimeStyle::CHROME);
    println!("[s1] browser created, runtime style chrome={chrome}");
}

pub fn on_load_end(browser: &Browser, frame: &Frame) {
    let url = us(&frame.url());
    let (browser, frame) = (browser.clone(), frame.clone());
    // Give the page a few seconds to start rendering before probing it.
    after(4000, move || {
        let probe = if url.starts_with("chrome://") {
            CHROME_PAGE_JS
        } else {
            PROBE_JS
        };
        frame.execute_java_script(Some(&cs(probe)), None, 0);
        // The probe counts frames for two seconds; then take the picture and move on.
        after(3000, move || {
            let step = STEP.get();
            let shot = std::env::current_dir()
                .unwrap()
                .join(format!("target/shots/s1-{step}.png"));
            let next = browser.clone();
            cdp::screenshot(&browser, shot, move || {
                STEP.set(step + 1);
                if arg("url").is_none() && step + 1 < STEPS.len() {
                    if let Some(frame) = next.main_frame() {
                        frame.load_url(Some(&cs(STEPS[step + 1])));
                    }
                } else {
                    println!("[s1] done");
                }
            });
        });
    });
}

/// What the page itself can see: WebGL renderer string, WebGPU adapter, frame rate.
const PROBE_JS: &str = r#"(async () => {
  const out = { url: location.href, crossOriginIsolated: self.crossOriginIsolated };
  try {
    const gl = document.createElement('canvas').getContext('webgl2');
    const ext = gl && gl.getExtension('WEBGL_debug_renderer_info');
    out.webgl = gl ? {
      version: gl.getParameter(gl.VERSION),
      vendor: ext && gl.getParameter(ext.UNMASKED_VENDOR_WEBGL),
      renderer: ext && gl.getParameter(ext.UNMASKED_RENDERER_WEBGL),
    } : 'no webgl2 context';
  } catch (e) { out.webgl = String(e); }
  try {
    const adapter = navigator.gpu && await navigator.gpu.requestAdapter();
    if (adapter) {
      const i = adapter.info;
      const device = await adapter.requestDevice();
      out.webgpu = {
        vendor: i.vendor, architecture: i.architecture, device: i.device,
        description: i.description, fallback: i.isFallbackAdapter,
        features: adapter.features.size, maxTextureDimension2D: adapter.limits.maxTextureDimension2D,
        deviceCreated: !!device,
      };
    } else {
      out.webgpu = navigator.gpu ? 'no adapter' : 'navigator.gpu missing';
    }
  } catch (e) { out.webgpu = String(e); }
  let frames = 0;
  const t0 = performance.now();
  await new Promise(done => {
    const tick = () => { frames++; performance.now() - t0 < 2000 ? requestAnimationFrame(tick) : done(); };
    requestAnimationFrame(tick);
  });
  out.fps = Math.round(frames / 2);
  out.canvases = [...document.querySelectorAll('canvas, iframe')].map(e => e.tagName + ' ' + e.clientWidth + 'x' + e.clientHeight);
  console.log('SPIKE:s1 ' + JSON.stringify(out));
})();"#;

/// chrome:// pages are built from web components: collect the text through the shadow roots.
/// For chrome://gpu start at the feature table.
const CHROME_PAGE_JS: &str = r#"(() => {
  const text = n => n.nodeType === 3 ? n.textContent
    : [...(n.shadowRoot ? n.shadowRoot.childNodes : n.childNodes)].map(text).join(' ');
  const all = text(document.body).replace(/\s+/g, ' ');
  const from = Math.max(0, all.indexOf('Graphics Feature Status'));
  console.log('SPIKE:s1 chrome-page ' + all.slice(from, from + 1400));
})();"#;
