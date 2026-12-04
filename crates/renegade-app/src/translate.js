// The page translator's side in the page (docs/specs/translate.md, D177): a library Shield's
// page agent loads in the top frame the first time the app asks it to translate. It is an
// expression: a function the agent calls with its `send`; it returns the function the app's
// translator messages (`tr`) go to.
//
// It gathers the page's text, in document order: text nodes and the attributes people read
// (title, alt, placeholder, aria-label, a button's value), never inside scripts, styles, code,
// form fields, editable areas or what the page marks translate="no" / .notranslate. It sends it
// to the app in batches ({ t: 'tr', n, texts }); the app answers each batch with the
// translations, checked, or null where a string stays as it was. They go back as text
// (nodeValue, setAttribute), never as markup. Text the page adds or changes later is gathered
// too. `undo` puts every original back.
(function (send) {
  'use strict';
  const doc = document;
  const { stringify } = JSON;
  const { FILTER_ACCEPT, FILTER_REJECT, FILTER_SKIP, SHOW_ELEMENT, SHOW_TEXT } = NodeFilter;
  // The app's limits (translate.rs): it refuses a batch past them.
  const BATCH_STRINGS = 60;
  const BATCH_CHARS = 6000;
  const STRING_CHARS = 3000;
  const PAGE_BATCHES = 300;
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEXTAREA', 'CODE', 'PRE', 'KBD', 'SAMP',
    'VAR', 'TEMPLATE', 'IFRAME', 'OBJECT', 'CANVAS', 'SELECT', 'OPTION', 'svg', 'math']);
  const ATTRIBUTES = ['title', 'alt', 'placeholder', 'aria-label'];
  const LETTER = /\p{L}/u;

  let on = false;
  let sent = 0; // batches sent this page; their numbers go on rising after an undo
  let counted = 0; // batches sent since the last go, for the page's limit
  let timer = 0;
  let queue = []; // items gathered, not sent: { node } or { el, name }
  const batches = new Map(); // batch number → its items
  // What was put in, to put the originals back: an item and [original, translation].
  const changed = new Map();
  // What this put into each node or element, so its own changes are not gathered again.
  let put = new WeakMap();
  let queued = new WeakSet();

  // An element whose text is not to be translated, with its subtree.
  const skipped = (el) =>
    SKIP.has(el.tagName) || el.translate === false || el.isContentEditable ||
    el.classList.contains('notranslate');
  const worth = (text) => !!text && text.length <= STRING_CHARS && LETTER.test(text);
  function remember(item, original, text) {
    changed.set(item, [original, text]);
    const target = item.node || item.el;
    if (!put.has(target)) put.set(target, new Set());
    put.get(target).add(text);
  }

  function add(item) {
    queue.push(item);
    clearTimeout(timer);
    timer = setTimeout(flush, queue.length >= BATCH_STRINGS ? 0 : 300);
  }

  function gatherAttributes(el) {
    for (const name of ATTRIBUTES) {
      if (worth(el.getAttribute(name))) add({ el, name, original: el.getAttribute(name) });
    }
    if (el.tagName === 'INPUT' && (el.type === 'submit' || el.type === 'button') && worth(el.value)) {
      add({ el, name: 'value', original: el.getAttribute('value') ?? el.value });
    }
  }

  // Everything worth translating under `root` (an element or a text node).
  function gather(root) {
    if (!on || !root) return;
    if (root.nodeType === 3) {
      if (!queued.has(root) && worth(root.nodeValue.trim()) && !inSkipped(root.parentElement)) {
        queued.add(root);
        add({ node: root, original: root.nodeValue });
      }
      return;
    }
    if (root.nodeType !== 1 || inSkipped(root)) return;
    const walker = doc.createTreeWalker(root, SHOW_ELEMENT | SHOW_TEXT, (node) => {
      if (node.nodeType === 1) return skipped(node) ? FILTER_REJECT : FILTER_ACCEPT;
      return FILTER_ACCEPT;
    });
    for (let node = walker.currentNode; node; node = walker.nextNode()) {
      if (node.nodeType === 1) {
        if (!queued.has(node)) {
          queued.add(node);
          gatherAttributes(node);
        }
      } else if (!queued.has(node) && worth(node.nodeValue.trim())) {
        queued.add(node);
        add({ node, original: node.nodeValue });
      }
    }
  }

  function inSkipped(el) {
    for (let e = el; e; e = e.parentElement) if (skipped(e)) return true;
    return false;
  }

  function flush() {
    timer = 0;
    while (queue.length && counted < PAGE_BATCHES) {
      const items = [];
      let chars = 0;
      while (queue.length && items.length < BATCH_STRINGS) {
        const length = queue[0].original.length;
        if (items.length && chars + length > BATCH_CHARS) break;
        chars += length;
        items.push(queue.shift());
      }
      const n = sent++;
      counted++;
      batches.set(n, items);
      send(stringify({ t: 'tr', n, texts: items.map((i) => i.original) }));
    }
    queue = [];
  }

  // A batch's translations: each in place where the page still shows its original.
  function apply(n, texts) {
    const items = batches.get(n);
    batches.delete(n);
    if (!on || !items) return;
    items.forEach((item, i) => {
      const text = texts[i];
      if (typeof text !== 'string') return;
      if (item.node) {
        if (item.node.nodeValue !== item.original) return;
        item.node.nodeValue = text;
        remember(item, item.original, text);
      } else if (item.name === 'value' && !item.el.hasAttribute('value')) {
        if (item.el.value !== item.original) return;
        item.el.value = text;
        remember(item, item.original, text);
      } else {
        if (item.el.getAttribute(item.name) !== item.original) return;
        item.el.setAttribute(item.name, text);
        remember(item, item.original, text);
      }
    });
  }

  // Text the page adds or changes from now on; not what this put in itself.
  const ours = (node, value) => !!put.get(node)?.has(value);
  const observer = new MutationObserver((records) => {
    for (const r of records) {
      if (r.type === 'childList') {
        r.addedNodes.forEach(gather);
      } else if (r.type === 'characterData') {
        if (ours(r.target, r.target.nodeValue)) continue;
        queued.delete(r.target);
        gather(r.target);
      } else if (!ours(r.target, r.target.getAttribute(r.attributeName))) {
        const value = r.target.getAttribute(r.attributeName);
        if (worth(value) && !inSkipped(r.target)) add({ el: r.target, name: r.attributeName, original: value });
      }
    }
  });

  function go() {
    if (on) return;
    on = true;
    counted = 0;
    gather(doc.body);
    observer.observe(doc.documentElement, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ATTRIBUTES,
    });
  }

  function undo() {
    on = false;
    observer.disconnect();
    clearTimeout(timer);
    queue = [];
    batches.clear();
    for (const [item, [original, translation]] of changed) {
      if (item.node) {
        if (item.node.nodeValue === translation) item.node.nodeValue = original;
      } else if (item.name === 'value' && !item.el.hasAttribute('value')) {
        if (item.el.value === translation) item.el.value = original;
      } else if (item.el.getAttribute(item.name) === translation) {
        item.el.setAttribute(item.name, original);
      }
    }
    changed.clear();
    // Gathered again on the next go.
    put = new WeakMap();
    queued = new WeakSet();
  }

  return function receive(tr) {
    if (tr.go) go();
    else if (tr.undo) undo();
    else if (Number.isInteger(tr.n) && Array.isArray(tr.texts)) apply(tr.n, tr.texts);
  };
})
