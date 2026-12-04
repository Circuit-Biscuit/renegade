// Shield's layer 1 in GeckoView (D151). Every http(s) request is asked of the app through
// native messaging (Kotlin, then Rust's `Shield.check`), and its verdict applied here: cancel,
// a stand-in, or a rewrite (another address, referrer, Sec-GPC, no cookies).
//
// ponytail: one native round trip per request. S11's ⚠: if it proves too slow on a device, the
// filter engine moves in here as WebAssembly.

const URLS = { urls: ["http://*/*", "https://*/*"] };

// Firefox's request types, as Shield's `ResourceKind`.
const KINDS = {
  main_frame: "MAIN_FRAME", sub_frame: "SUB_FRAME", stylesheet: "STYLESHEET", script: "SCRIPT",
  image: "IMAGE", imageset: "IMAGE", font: "FONT", media: "MEDIA", xmlhttprequest: "XHR",
  ping: "PING", beacon: "PING", object: "OBJECT", object_subrequest: "OBJECT",
};

// Header changes, by request, from the verdict in onBeforeRequest to onBeforeSendHeaders.
const headers = new Map();

browser.webRequest.onBeforeRequest.addListener(async (d) => {
  const top = d.frameAncestors && d.frameAncestors.length
    ? d.frameAncestors[d.frameAncestors.length - 1].url
    : d.documentUrl;
  let v;
  try {
    v = JSON.parse(await browser.runtime.sendNativeMessage("renegade", {
      url: d.url,
      method: d.method,
      kind: KINDS[d.type] || "OTHER",
      source: d.originUrl || "",
      page: d.type === "main_frame" ? d.url : (top || ""),
    }));
  } catch (e) {
    return {}; // the app did not answer: let it through rather than break the page
  }
  switch (v.verdict) {
    case "block":
      return { cancel: true };
    case "stand-in":
      return { redirectUrl: "data:" + v.mime + ";base64," + v.body };
    case "rewrite":
      if (v.referrer || v.gpc || !v.cookies) headers.set(d.requestId, v);
      if (v.url) return { redirectUrl: v.url };
  }
  return {};
}, URLS, ["blocking"]);

browser.webRequest.onBeforeSendHeaders.addListener((d) => {
  const v = headers.get(d.requestId);
  if (!v) return {};
  headers.delete(d.requestId);
  const out = d.requestHeaders.filter((h) => {
    const name = h.name.toLowerCase();
    return !(v.referrer && name === "referer") && !(!v.cookies && name === "cookie");
  });
  if (v.referrer) out.push({ name: "Referer", value: v.referrer });
  if (v.gpc) out.push({ name: "Sec-GPC", value: "1" });
  return { requestHeaders: out };
}, URLS, ["blocking", "requestHeaders"]);

// A request that never sent its headers (cancelled, failed) leaves nothing behind.
const forget = (d) => headers.delete(d.requestId);
browser.webRequest.onErrorOccurred.addListener(forget, URLS);
browser.webRequest.onCompleted.addListener(forget, URLS);
