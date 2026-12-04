// Shield's page agent: layer 2 and Cookie Monster of docs/specs/shield.md. The engine runs it in
// every http and https frame of a tab, in the page's own world, before any of the page's scripts
// (spike S4). It is an expression: a function the engine calls with `send`, which passes a JSON
// message to the app, the tab's data (JSON), and `load`, which runs one of the app's libraries
// (autoconsent) in the frame and returns its value, and what the engine ran in the frame just
// before it (the site's scriptlets, a JSON list of names, or nothing); it returns the function
// the app's answers come to. The page's scripts run after it and cannot reach `send`. They can
// disturb the agent, which shares their world (ponytail: an isolated world when the engine
// offers one, S4's open points); the app checks everything it says.
//
// What it does, in order:
// - hides, with stylesheets, what the lists' cosmetic rules name: the generic rules the tab
//   starts with, at once, before the page is drawn; then the frame's own answer, which replaces
//   them; then the generic rules for the classes and ids the page uses, as the app answers the
//   names it is sent;
// - the list-free heuristics of the `shield-core` pack, which only ever hide: stylesheet rules
//   from the tab's data at once (frames in ad sizes from another origin, links through ad click
//   servers, sponsored links with a picture), and ad labels ("Advertisement") found in the text;
// - the frame's procedural rules (`:has-text()`, `:upward()`… and the `:remove()`, `:style()`
//   actions), run on the page as it changes, a few milliseconds at a time;
// - stops the frames a list's rule hides (they still load and track when only hidden), and
//   collapses the containers a hide leaves empty;
// - refuses the cookie banner (Cookie Monster), never accepting it;
// - runs the site's recipe steps (docs/specs/recipes.md) once the document is ready;
// - finds the script that keeps putting back what a list's rule hid (layer 3's attribution);
// - guards a video site's player against the ads it plays anyway, as the site's pack says;
// - skips a video's sponsor reads and marks its other segments on the progress bar, from
//   SponsorBlock's segments the app looked up (with an Undo, and the credit);
// - and, once the page settles, checks it still works (the verifier): fixes what it can at once
//   (content Shield hid, an anti-adblock wall, a locked scroll) and tells the app the rest
//   (symbols a refused script would have defined, a recipe's own probes);
// - tells the app the page's language, for the offer to translate it, and runs the app's page
//   translator when asked (translate.js in renegade-app, D177);
// - and tells the app what it did, rule by rule, the scriptlets that ran before it too: the page
//   ledger (rule 7).
(function (send, data, load, ran) {
  'use strict';
  // Taken before the page's scripts can replace them.
  const doc = document;
  const { stringify, parse } = JSON;
  const style = getComputedStyle;
  const Sheet = CSSStyleSheet;
  const clock = performance.now.bind(performance);
  const StackError = Error;
  const origin = location.origin;
  const { FILTER_REJECT, FILTER_SKIP, SHOW_ELEMENT, SHOW_TEXT } = NodeFilter;
  // The counter that marks what hid an element: a name of this agent's own, which the page
  // cannot guess to make its own elements look hidden by Shield.
  const MARK = `renegade-${Math.random().toString(36).slice(2, 10)}`;
  const marked = new RegExp(`^${MARK} (\\d+)$`);

  // Every rule that hid or changed something, in order: an element's mark is the index of its
  // rule. `list` rules come from the filter lists, `heuristic` from the pack (hidden only, never
  // stopped), `gap` are containers collapsed after a hide.
  const rules = [];
  const kinds = [];
  const numbers = new Map();
  function mark(name, kind) {
    let n = numbers.get(name);
    if (n === undefined) {
      n = rules.length;
      rules.push(name);
      kinds.push(kind);
      numbers.set(name, n);
    }
    return n;
  }

  const hidden = (n) => `display:none!important;counter-reset:${MARK} ${n}!important`;
  const cssRule = (selector, kind, name = selector) => `${selector}{${hidden(mark(name, kind))}}\n`;

  // -----------------------------------------------------------------------------------------
  // Stylesheets.

  const first = new Sheet(); // what the frame starts with, then its answer to `start`
  const heuristics = new Sheet();
  const sheets = [first, heuristics];
  const inSheets = new Set();
  let firstSelectors = [];

  // The page may set its own adopted stylesheets and drop ours: put them back, in the document
  // and in every open shadow root.
  function adoptInto(target) {
    const adopted = target.adoptedStyleSheets;
    const missing = sheets.filter((sheet) => !adopted.includes(sheet));
    if (missing.length) target.adoptedStyleSheets = [...adopted, ...missing];
  }
  function adopt() {
    adoptInto(doc);
    for (const root of roots) adoptInto(root);
  }

  // -----------------------------------------------------------------------------------------
  // Shadow roots (web components). The agent's stylesheets are adopted into every open root, and
  // the passes, the survey, the verifier and the cookie banner's last resort look inside them.
  // Open roots are found as a script attaches them, and in the page as it is looked at (roots the
  // page's HTML declares). Closed roots are left alone: a component closes its root to keep the
  // page's scripts out, and the agent runs as one of them. ponytail: the wrapped `attachShadow`
  // is visible to the page, like the attribution's wrappers; a closed root could be reached the
  // same way if the owner wants it.

  const roots = new Set(); // open shadow roots of this document
  let idle = false; // nothing to do in this frame: no roots are taken on
  // An element's parent, from the top of a shadow root to its host.
  const parentOf = (e) => e.parentElement || e.parentNode?.host || null;

  function addRoot(root) {
    if (idle || roots.has(root) || root.ownerDocument !== doc) return;
    roots.add(root);
    adoptInto(root);
    // A component may set its own stylesheets right after attaching its root (Lit does).
    queueMicrotask(() => adoptInto(root));
    observer.observe(root, watching);
    noteAll(root);
    flush();
    pending.push(root);
    later();
  }

  // The open roots under `scope`, the page's own and those attached before the agent knew.
  function findRoots(scope) {
    if (scope.shadowRoot) addRoot(scope.shadowRoot);
    const walker = doc.createTreeWalker(scope, SHOW_ELEMENT);
    for (let e = walker.nextNode(); e; e = walker.nextNode()) if (e.shadowRoot) addRoot(e.shadowRoot);
  }

  // The document and its open roots that are in it, for a rule's search.
  const scopes = () => [doc, ...[...roots].filter((root) => root.isConnected)];

  const attachShadow = Element.prototype.attachShadow;
  Element.prototype.attachShadow = function (...args) {
    const root = attachShadow.apply(this, args);
    if (root.mode === 'open') addRoot(root);
    return root;
  };

  // A rule the engine cannot parse is left out; the others stay.
  function start(selectors) {
    for (const selector of firstSelectors) inSheets.delete(selector);
    firstSelectors = (selectors || []).filter((s) => typeof s === 'string' && !inSheets.has(s));
    for (const selector of firstSelectors) inSheets.add(selector);
    first.replaceSync(firstSelectors.map((s) => cssRule(s, 'list')).join(''));
    adopt();
    soon();
  }

  function hide(selectors) {
    const fresh = selectors.filter((s) => typeof s === 'string' && !inSheets.has(s));
    if (!fresh.length) return;
    for (const selector of fresh) inSheets.add(selector);
    const sheet = new Sheet();
    sheet.replaceSync(fresh.map((s) => cssRule(s, 'list')).join(''));
    sheets.push(sheet);
    adopt();
    soon();
  }

  // -----------------------------------------------------------------------------------------
  // Heuristics.

  let labels = new Set(); // ad labels, lower case
  let labelling = false; // the app said generic rules apply here

  function startHeuristics(pack) {
    if (!pack) return;
    let css = '';
    const own = `:not([src^="${origin}"]):not([src^="/"]):not([src^="."])`;
    for (const [width, height] of pack.frameSizes || []) {
      const name = `heuristic: ad-size frame ${width}x${height}`;
      css += cssRule(`iframe[width="${width}"][height="${height}"]${own}`, 'heuristic', name);
    }
    for (const server of pack.clicks || []) {
      css += cssRule(`a[href*="${server}"]`, 'heuristic', `heuristic: ad click through ${server}`);
    }
    css += cssRule('a[rel~="sponsored"]:has(img, picture, video)', 'heuristic', 'heuristic: sponsored link');
    heuristics.replaceSync(css);
    labels = new Set((pack.labels || []).map((label) => label.toLowerCase()));
  }

  // An element whose whole text is an ad label, and that does nothing when clicked.
  const quiet = 'a, button, label, option, select, input, textarea, [role=button], [role=tab], [role=option], [role=menuitem]';
  function findLabels(root) {
    const walker = doc.createTreeWalker(root, SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const text = node.nodeValue.trim();
      if (!text || text.length > 40 || !labels.has(text.toLowerCase())) continue;
      const element = node.parentElement;
      if (!element || element === doc.body || element.closest(quiet)) continue;
      if (element.textContent.trim().toLowerCase() !== text.toLowerCase()) continue;
      setHidden(element, mark(`heuristic: label "${text}"`, 'heuristic'));
    }
  }

  // -----------------------------------------------------------------------------------------
  // Changes to elements' own styles: hiding by a procedural rule, a heuristic or a collapse.
  // What was there before is kept, so that a change can be undone.

  const changed = new Map(); // element → its style before, and the mark set
  function setHidden(element, n) {
    if (changed.has(element)) return;
    const s = element.style;
    changed.set(element, {
      n,
      display: [s.getPropertyValue('display'), s.getPropertyPriority('display')],
      counter: [s.getPropertyValue('counter-reset'), s.getPropertyPriority('counter-reset')],
    });
    s.setProperty('display', 'none', 'important');
    s.setProperty('counter-reset', `${MARK} ${n}`, 'important');
  }

  function undo(element) {
    const before = changed.get(element);
    if (!before) return;
    changed.delete(element);
    element.style.setProperty('display', ...before.display);
    element.style.setProperty('counter-reset', ...before.counter);
  }

  function undoKinds(...which) {
    for (const [element, before] of changed) if (which.includes(kinds[before.n])) undo(element);
  }

  // -----------------------------------------------------------------------------------------
  // Procedural rules, as `adblock` gives them: `{ selector: [{ type, arg }…], action? }`.

  // `/…/flags` with flags a regular expression may have; anything else is text (a path too).
  const regex = /^\/(.+)\/([dgimsuvy]*)$/;
  function textTest(arg) {
    const r = regex.exec(arg);
    if (!r) return (text) => text.includes(arg);
    try {
      const re = new RegExp(r[1], r[2]);
      return (text) => re.test(text);
    } catch {
      return () => false;
    }
  }
  // An exact value, or a regular expression.
  function valueTest(arg) {
    const r = regex.exec(arg);
    if (!r) return (value) => value === arg;
    return textTest(arg);
  }
  const unquote = (s) => s.trim().replace(/^(["'])(.*)\1$/, '$2');

  // A CSS selector after a procedural operator: relative to each element found so far.
  function relative(element, arg) {
    const s = arg.trimStart();
    const combinator = s[0];
    if (combinator === '+' || combinator === '~') {
      const rest = s.slice(1).trim();
      const found = [];
      for (let next = element.nextElementSibling; next; next = next.nextElementSibling) {
        if (next.matches(rest)) found.push(next);
        if (combinator === '+') break;
      }
      return found;
    }
    if (combinator === '>' || s !== arg) return [...element.querySelectorAll(`:scope ${s}`)];
    return element.matches(arg) ? [element] : []; // no combinator: the element itself
  }

  function cssTest(arg, pseudo) {
    const at = arg.indexOf(':');
    const property = arg.slice(0, at).trim();
    const test = valueTest(arg.slice(at + 1).trim());
    return (element) => test(style(element, pseudo).getPropertyValue(property));
  }

  // `name`, `name="value"`, `name=/value/`, `/name/=/value/`.
  function attrTest(arg) {
    const at = arg.startsWith('/') ? arg.indexOf('/=') + 1 : arg.indexOf('=');
    const name = valueTest(unquote(at > 0 ? arg.slice(0, at) : arg));
    const value = at > 0 ? valueTest(unquote(arg.slice(at + 1))) : () => true;
    return (element) => [...element.attributes].some((a) => name(a.name) && value(a.value));
  }

  function upward(element, arg) {
    if (/^\d+$/.test(arg)) {
      let up = element;
      for (let i = +arg; up && i > 0; i--) up = up.parentElement;
      return up;
    }
    return element.parentElement?.closest(arg);
  }

  function xpath(element, arg) {
    const found = doc.evaluate(arg, element, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
    const out = [];
    for (let i = 0; i < found.snapshotLength; i++) {
      if (found.snapshotItem(i).nodeType === 1) out.push(found.snapshotItem(i));
    }
    return out;
  }

  const operators = {
    // ponytail: every open root is searched for every rule, each pass; fine for a few hundred
    // components, a root's rules by its host's site if a page ever has thousands.
    'css-selector': (elements, arg, firstStep) =>
      firstStep ? scopes().flatMap((scope) => [...scope.querySelectorAll(arg)]) : elements.flatMap((e) => relative(e, arg)),
    'has-text': (elements, arg) => {
      const test = textTest(arg);
      return elements.filter((e) => test(e.textContent));
    },
    'min-text-length': (elements, arg) => elements.filter((e) => e.textContent.length >= +arg),
    'matches-attr': (elements, arg) => elements.filter(attrTest(arg)),
    'matches-css': (elements, arg) => elements.filter(cssTest(arg, null)),
    'matches-css-before': (elements, arg) => elements.filter(cssTest(arg, '::before')),
    'matches-css-after': (elements, arg) => elements.filter(cssTest(arg, '::after')),
    'matches-path': (elements, arg) => (textTest(arg)(location.pathname + location.search) ? elements : []),
    upward: (elements, arg) => elements.map((e) => upward(e, arg)).filter(Boolean),
    xpath: (elements, arg) => elements.flatMap((e) => xpath(e, arg)),
  };

  function describe(filter) {
    let text = '';
    for (const { type, arg } of filter.selector) text += type === 'css-selector' ? arg : `:${type}(${arg})`;
    const action = filter.action;
    if (action) text += `:${action.type}(${action.arg ?? ''})`;
    return text;
  }

  function select(filter) {
    let elements = [];
    filter.selector.forEach(({ type, arg }, i) => {
      const operator = operators[type];
      elements = operator && (i === 0 || elements.length) ? [...new Set(operator(elements, String(arg), i === 0))] : [];
    });
    return elements;
  }

  const styleFilters = new Sheet(); // procedural rules that are plain CSS: a selector and a style
  let procedural = []; // { filter, name, n, done }
  const applied = new Map(); // a rule's actions other than hiding: rule → elements changed

  function startProcedural(filters) {
    let css = '';
    procedural = [];
    for (const filter of filters || []) {
      if (!filter || !Array.isArray(filter.selector) || !filter.selector.length) continue;
      const name = describe(filter);
      const plain = filter.selector.length === 1 && filter.selector[0].type === 'css-selector';
      if (plain && filter.action?.type === 'style') {
        css += `${filter.selector[0].arg}{${filter.action.arg}}\n`;
        procedural.push({ name, styleOnly: filter.selector[0].arg });
        continue;
      }
      procedural.push({ filter, name, n: mark(name, 'list'), done: new WeakSet() });
    }
    styleFilters.replaceSync(css);
    if (!sheets.includes(styleFilters)) sheets.push(styleFilters);
    adopt();
  }

  function act(rule, element) {
    if (rule.done.has(element)) return;
    rule.done.add(element);
    const action = rule.filter.action;
    if (!action) return setHidden(element, rule.n);
    const arg = String(action.arg ?? '');
    if (action.type === 'remove') element.remove();
    else if (action.type === 'remove-attr') for (const name of arg.split('|')) element.removeAttribute(name);
    else if (action.type === 'remove-class') element.classList.remove(...arg.split('|'));
    else if (action.type === 'style') {
      for (const declaration of arg.split(';')) {
        const at = declaration.indexOf(':');
        if (at < 0) continue;
        const value = declaration.slice(at + 1).trim();
        const important = /!\s*important$/.test(value);
        element.style.setProperty(declaration.slice(0, at).trim(), value.replace(/!\s*important$/, '').trim(), important ? 'important' : '');
      }
    } else return;
    applied.set(rule.name, (applied.get(rule.name) || 0) + 1);
    soon();
  }

  // -----------------------------------------------------------------------------------------
  // Hidden ad frames still load and track: one a list's rule hides is stopped (its address is
  // swapped for `about:blank`; a frame of the page's own origin is left alone). Heuristics only
  // hide. The ladder is `stop → hide → allow`.

  const stopped = new Map(); // frame → its address
  function hiddenByList(element) {
    for (let e = element; e; e = parentOf(e)) {
      const computed = style(e);
      if (computed.display !== 'none') continue;
      const mark = marked.exec(computed.counterReset);
      return mark ? kinds[+mark[1]] === 'list' : false;
    }
    return false;
  }

  // Not before the app has answered: the frame's own rules may show it, or Shield be paused.
  function stop(frame) {
    const src = frame.src;
    if (generic === undefined || !/^https?:/.test(src) || src.startsWith(`${origin}/`)) return;
    if (stopped.get(frame) === src || !hiddenByList(frame)) return;
    stopped.set(frame, src);
    frame.src = 'about:blank';
    soon();
  }

  // A stopped frame nothing hides any more loads again.
  function restart() {
    for (const [frame, src] of stopped) {
      if (frame.isConnected && hiddenByList(frame)) continue;
      stopped.delete(frame);
      if (frame.isConnected && frame.src === 'about:blank') frame.src = src;
    }
  }

  // -----------------------------------------------------------------------------------------
  // Collapsing: a container left with nothing to show after a hide is hidden too, up to three
  // levels up, and shown again once it has something.

  function empty(element) {
    if (element.shadowRoot) return false; // what it shows is in its root, not its children
    for (const node of element.childNodes) {
      if (node.nodeType === 3 && node.nodeValue.trim()) return false;
      if (node.nodeType === 1 && style(node).display !== 'none') return false;
    }
    return true;
  }

  const STOP_AT = new Set(['BODY', 'HTML', 'MAIN', 'ARTICLE']);
  function collapse(element, n) {
    const name = `gap: ${rules[n]}`;
    for (let up = element.parentElement, level = 0; up && level < 3; up = up.parentElement, level++) {
      if (STOP_AT.has(up.tagName) || changed.has(up) || !empty(up)) return;
      setHidden(up, mark(name, 'gap'));
    }
  }

  // -----------------------------------------------------------------------------------------
  // The passes that look at the page: the procedural rules, ad labels and frames to stop, after
  // changes, a few milliseconds at a time; the survey for the ledger, a second after.

  let generic; // undefined until the app answers `start`: whether generic rules apply here
  let pending = []; // elements added since the last pass
  let passTimer = 0;
  function later() {
    if (!passTimer) passTimer = setTimeout(pass, 100);
  }

  function pass() {
    passTimer = 0;
    const until = clock() + 8;
    // An element added with its ancestor is looked at with it, not again.
    const queued = new Set(pending);
    const tops = pending.filter((top) => {
      for (let up = top.parentElement; up; up = up.parentElement) if (queued.has(up)) return false;
      return true;
    });
    pending = [];
    while (tops.length) {
      const root = tops.pop();
      if (!root.isConnected) continue;
      findRoots(root); // looked at in a pass of their own
      if (labelling) findLabels(root);
      // An element a list's rule hides as it comes in: the survey does not look inside a
      // container collapsed around such elements, so it is counted here too.
      if (surveyed && root.nodeType === 1) {
        const mark = marked.exec(style(root).counterReset);
        if (mark && kinds[+mark[1]] === 'list') noteHidden(root, +mark[1]);
      }
      const frames = root.tagName === 'IFRAME' ? [root] : root.querySelectorAll('iframe');
      for (const frame of frames) stop(frame);
      if (clock() > until) {
        pending.push(...tops);
        return later();
      }
    }
    for (const rule of procedural) {
      if (!rule.filter) continue;
      try {
        for (const element of select(rule.filter)) act(rule, element);
      } catch {
        // A rule the engine cannot run (a bad selector or expression) does nothing.
      }
    }
  }

  // The elements Shield's mark hides, each with its rule's number: under `root`, and in the open
  // roots of the elements shown there (a root found here is taken on).
  function marks(root, found = []) {
    const inside = [];
    const walker = doc.createTreeWalker(root, SHOW_ELEMENT, {
      acceptNode(element) {
        const computed = style(element);
        if (computed.display !== 'none') {
          if (element.shadowRoot) inside.push(element.shadowRoot);
          return FILTER_SKIP;
        }
        const mark = marked.exec(computed.counterReset);
        if (mark) found.push([element, +mark[1]]);
        return FILTER_REJECT;
      },
    });
    while (walker.nextNode());
    for (const shadow of inside) {
      addRoot(shadow);
      marks(shadow, found);
    }
    return found;
  }

  let surveys = 0;
  let surveyTimer = 0;
  let said = '';
  function soon() {
    if (!surveyTimer && surveys < 20 && (rules.length || applied.size)) surveyTimer = setTimeout(survey, 1000);
  }

  function survey() {
    surveyTimer = 0;
    surveys++;
    adopt();
    // Containers collapsed that now have something to show come back, and frames nothing hides.
    for (const [element, before] of changed) if (kinds[before.n] === 'gap' && !empty(element)) undo(element);
    restart();
    for (const root of roots) if (!root.isConnected) roots.delete(root); // found again if it comes back
    const root = doc.documentElement;
    if (!root) return;
    const by = new Map();
    let elements = 0;
    for (const [element, n] of marks(root)) {
      if (kinds[n] !== 'gap' && generic !== false) collapse(element, n);
      if (kinds[n] === 'list') for (const frame of element.tagName === 'IFRAME' ? [element] : element.querySelectorAll('iframe')) stop(frame);
    }
    // Counted after collapsing: an element inside a collapsed container counts once, as the gap.
    for (const [element, n] of marks(root)) {
      elements++;
      by.set(rules[n], (by.get(rules[n]) || 0) + 1);
      if (kinds[n] === 'list') noteHidden(element, n);
    }
    surveyed = true;
    for (const rule of procedural) {
      if (rule.styleOnly) {
        const count = scopes().reduce((sum, scope) => sum + scope.querySelectorAll(rule.styleOnly).length, 0);
        if (count) by.set(rule.name, count);
        elements += count;
      }
    }
    for (const [name, count] of applied) {
      // A scriptlet changed no element: it is in the ledger, not in the count.
      if (!name.startsWith('scriptlet: ')) elements += count;
      by.set(name, (by.get(name) || 0) + count);
    }
    const message = stringify({ t: 'hidden', elements, frames: stopped.size, rules: [...by] });
    if (message !== said) {
      said = message;
      send(message);
    }
  }

  // -----------------------------------------------------------------------------------------
  // Cookie Monster: the cookie banner refused, never accepted. autoconsent, which the engine
  // runs here on request, drives the consent platform's own opt-out path (its rules), clicks a
  // banner's own "reject" button when no rule names it (its heuristics, in their mode that
  // only rejects), or hides a banner that has no refusal (its cosmetic rules). When it found no
  // banner at all, or failed, the last resort hides one that the pack's words name and lets the
  // page scroll again. Hiding gives no consent. Not where Shield is paused: the app's answer
  // says so, and only then does this start.

  let consentTables = { frames: [], words: [] };
  const topFrame = window.top === window;

  function consentFrame() {
    for (const pattern of consentTables.frames || []) {
      try {
        if (new RegExp(pattern).test(location.href)) return true;
      } catch {
        // A pattern this engine cannot read matches nothing.
      }
    }
    return false;
  }

  let consentSaid = '';
  function tellConsent(cmp, outcome) {
    const message = stringify({ t: 'consent', cmp: String(cmp || ''), outcome });
    if (message !== consentSaid) {
      consentSaid = message;
      send(message);
    }
  }

  function startConsent() {
    if (!topFrame && !consentFrame()) return;
    let library;
    try {
      library = load('consent');
    } catch {
      return; // no library: no Cookie Monster here
    }
    if (!library || typeof library.AutoConsent !== 'function') return;
    const rules = library.filterCompactRules(library.rules, { url: location.href, mainFrame: topFrame });
    const config = {
      autoAction: 'optOut',
      isMainWorld: true,
      enableHeuristicDetection: true,
      heuristicMode: 'reject', // never the modes that click "OK" or "Accept"
      enableHeuristicHitTest: true,
      enablePopupMutationObserver: true,
      logs: { lifecycle: false, rulesteps: false, detectionsteps: false, evals: false, errors: false, messages: false, waits: false },
    };
    // Configured through its own `init` message, as a browser does: a config given to the
    // constructor starts it before it can hide anything (`domActions` is not made yet).
    const init = { type: 'initResp', config, rules: { compact: rules } };
    let instance;
    instance = new library.AutoConsent((message) => fromConsent(message, () => instance, init), null, null);
    // autoconsent waits for the page to change before it looks again, so a quiet page may never
    // hear "nothing detected": the last resort also comes after five seconds without a platform.
    setTimeout(() => {
      if (!platformFound) lastResort(0);
    }, 5000);
  }

  let platformFound = false;

  // `instance()`: the AutoConsent that speaks, once its constructor has returned.
  function fromConsent(message, instance, init) {
    switch (message.type) {
      case 'cmpDetected':
      case 'popupFound':
        platformFound = true;
        break;
      case 'init':
        Promise.resolve().then(() => instance().receiveMessageCallback(init));
        break;
      case 'optOutResult':
        if (!message.result) {
          tellConsent(message.cmp, 'failed');
          lastResort();
        } else if (message.scheduleSelfTest) {
          setTimeout(() => instance().receiveMessageCallback({ type: 'selfTest' }), 2000);
        }
        break;
      case 'autoconsentDone':
        tellConsent(message.cmp, message.isCosmetic ? 'hidden' : 'refused');
        break;
      case 'selfTestResult':
        if (message.result) tellConsent(message.cmp, 'checked');
        break;
      case 'report':
        if (topFrame && message.state && message.state.lifecycle === 'nothingDetected') lastResort();
        break;
    }
  }

  let lastResortTried = false;
  function lastResort(delay = 1500) {
    if (lastResortTried || !topFrame) return;
    lastResortTried = true;
    setTimeout(findBanner, delay); // a banner may come late
  }

  // The outermost fixed or sticky element `element` is in, below `body`, across shadow roots.
  function pinnedAncestor(element) {
    let found = null;
    for (let e = element; e && e !== doc.body && e !== doc.documentElement; e = parentOf(e)) {
      const position = style(e).position;
      if (position === 'fixed' || position === 'sticky') found = e;
    }
    return found;
  }

  // The elements at a point, inside open shadow roots too (the document only sees their hosts).
  function hitsAt(x, y) {
    const hits = [];
    const looked = [doc];
    for (let i = 0; i < looked.length; i++) {
      for (const hit of looked[i].elementsFromPoint(x, y)) {
        hits.push(hit);
        if (hit.shadowRoot && !looked.includes(hit.shadowRoot)) looked.push(hit.shadowRoot);
      }
    }
    return hits;
  }

  // `e` and the open roots inside it, however deep: a banner's text and buttons may be a few
  // components down (iubenda's are), and a host's own text is empty.
  function withRoots(e) {
    const all = [e];
    for (let i = 0; i < all.length; i++) {
      if (all[i].shadowRoot) all.push(all[i].shadowRoot);
      for (const inner of all[i].querySelectorAll('*')) if (inner.shadowRoot) all.push(inner.shadowRoot);
    }
    return all;
  }
  // What a banner shows: a root's children that are drawn, not its stylesheets or a closed panel
  // (`innerText` gives the whole text of an element not drawn).
  const textOf = (e) =>
    withRoots(e)
      .map((s) => (s === e ? e.innerText || '' : [...s.children].filter((c) => c.checkVisibility()).map((c) => c.innerText || '').join(' ')))
      .join(' ');
  const BUTTONS = 'button, a, [role=button], input[type=button], input[type=submit]';

  // Where a banner sits: along the bottom, along the top, in the middle.
  function findBanner() {
    const words = (consentTables.words || []).map((word) => word.toLowerCase());
    if (!words.length || !doc.body) return;
    const [w, h] = [innerWidth, innerHeight];
    const points = [[w / 2, h - 20], [w / 2, h * 0.85], [20, h - 20], [w - 20, h - 20], [w / 2, 20], [w / 2, h / 2]];
    const looked = new Set();
    for (const [x, y] of points) {
      for (const hit of hitsAt(x, y)) {
        const banner = pinnedAncestor(hit);
        if (!banner || looked.has(banner)) continue;
        looked.add(banner);
        const text = textOf(banner).toLowerCase();
        if (text.length > 3000 || !words.some((word) => text.includes(word))) continue;
        if (!withRoots(banner).some((scope) => scope.querySelector(BUTTONS))) continue;
        setHidden(banner, mark('consent: cookie banner hidden', 'consent'));
        unlockScroll();
        tellConsent('generic', 'hidden');
        return;
      }
    }
  }

  // A banner that locked the page's scrolling: scrolling comes back with it gone.
  function unlockScroll() {
    for (const element of [doc.documentElement, doc.body]) {
      if (element && style(element).overflowY === 'hidden') element.style.setProperty('overflow', 'auto', 'important');
    }
  }

  // -----------------------------------------------------------------------------------------
  // Layer 3's attribution: a list's rule whose hidden elements keep coming back (new ones, survey
  // after survey) is watched where elements go into the page; the scripts in the call stack of
  // the one that puts an element back are named to the app, which may refuse it on the next
  // load. Nothing is watched before a rule needs it.

  let surveyed = false; // the first survey has run: elements hidden later are new
  const hiddenBefore = new WeakSet();
  const comeBack = new Map(); // rule → elements hidden since the first survey
  const watched = new Set(); // selectors of rules being watched
  const told = new Set(); // rules whose script was named
  let sentinel = false;

  function noteHidden(element, n) {
    if (hiddenBefore.has(element)) return;
    hiddenBefore.add(element);
    if (!surveyed) return;
    const count = (comeBack.get(n) || 0) + 1;
    comeBack.set(n, count);
    if (count >= 2 && !told.has(rules[n])) watch(rules[n]);
  }

  // The scripts in the call stack, innermost first, by web address (the agent's are not).
  function callers() {
    const stack = String(new StackError().stack || '');
    const found = stack.matchAll(/(https?:\/\/[^\s)]+?):\d+:\d+/g);
    return [...new Set([...found].map((m) => m[1]))].slice(0, 10);
  }

  function inserted(nodes) {
    for (const selector of watched) {
      for (const node of nodes) {
        if (node?.nodeType !== 1) continue;
        let hit = false;
        try {
          hit = node.matches(selector) || node.querySelector(selector) !== null;
        } catch {
          watched.delete(selector);
        }
        if (!hit) continue;
        const scripts = callers();
        watched.delete(selector);
        told.add(selector);
        if (scripts.length) send(stringify({ t: 'reinsert', rule: selector, scripts }));
        return;
      }
    }
  }

  function watch(selector) {
    watched.add(selector);
    if (sentinel) return;
    sentinel = true;
    const wrap = (proto, name, nodesOf) => {
      const original = proto[name];
      if (typeof original !== 'function') return;
      proto[name] = function (...args) {
        const result = original.apply(this, args);
        if (watched.size) inserted(nodesOf(this, args));
        return result;
      };
    };
    const first = (_, args) => [args[0]];
    wrap(Node.prototype, 'appendChild', first);
    wrap(Node.prototype, 'insertBefore', first);
    wrap(Node.prototype, 'replaceChild', first);
    for (const name of ['append', 'prepend', 'after', 'before', 'replaceWith']) wrap(Element.prototype, name, (_, args) => args);
    wrap(Element.prototype, 'insertAdjacentElement', (_, args) => [args[1]]);
    wrap(Element.prototype, 'insertAdjacentHTML', (self) => [self.parentElement || self]);
    const html = Object.getOwnPropertyDescriptor(Element.prototype, 'innerHTML');
    if (html?.set) {
      Object.defineProperty(Element.prototype, 'innerHTML', {
        ...html,
        set(value) {
          html.set.call(this, value);
          if (watched.size) inserted([this]);
        },
      });
    }
  }

  // -----------------------------------------------------------------------------------------
  // Recipe steps (docs/specs/recipes.md): a site's fixes, as data the app validated and gave
  // only to frames of that site. Run in order once the document is ready; a `wait` holds the
  // steps after it until its selector matches, at most its `ms`. What a step did goes in the
  // ledger as `recipe <id>: <verb> <selector>`. `optional` is the verifier's business (a step
  // that matched nothing fails the recipe only there).

  function runRecipes(recipes) {
    if (!Array.isArray(recipes) || !recipes.length) return;
    const go = () => {
      for (const recipe of recipes) runSteps(recipe, 0);
    };
    if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', go, { once: true });
    else go();
  }

  const acted = new Set(); // the selectors a step found elements for (Upkeep's `match` probe)

  function runSteps(recipe, from) {
    const steps = Array.isArray(recipe.steps) ? recipe.steps : [];
    for (let i = from; i < steps.length; i++) {
      const step = steps[i];
      if (step.do === 'wait') {
        const ms = Math.min(+step.ms || 0, 10000);
        const until = clock() + ms;
        const ready = () => {
          try {
            return !step.sel || doc.querySelector(step.sel) !== null;
          } catch {
            return true;
          }
        };
        const poll = () => (ready() || clock() >= until ? runSteps(recipe, i + 1) : setTimeout(poll, 100));
        if (step.sel) poll();
        else setTimeout(() => runSteps(recipe, i + 1), ms);
        return;
      }
      try {
        runStep(String(recipe.id), step);
      } catch {
        // A selector the engine cannot read does nothing.
      }
    }
  }

  // A click that would leave the page or send a form is not made: a recipe cannot navigate or
  // submit (recipes.md).
  function harmless(element) {
    const link = element.closest('a[href], area[href]');
    if (link && !/^\s*(#|javascript:)/i.test(link.getAttribute('href'))) return false;
    const control = element.closest('button, input');
    return !(control && control.form && (control.type === 'submit' || control.type === 'image'));
  }

  const UNCLAMP = [['max-height', 'none'], ['height', 'auto'], ['overflow', 'visible'], ['-webkit-line-clamp', 'unset'], ['mask-image', 'none'], ['-webkit-mask-image', 'none'], ['filter', 'none']];

  // Takes truncation off `element`: height limits, clamps, masks, blur, and a fade drawn over
  // its end by its own `::before` or `::after` (a gradient), hidden by a rule on `selector`.
  // ponytail: a fade that is an element of its own stays; the verifier's ending probe finds it.
  const fades = new Sheet();
  function unclamp(element, selector) {
    for (const [property, value] of UNCLAMP) element.style.setProperty(property, value, 'important');
    if (!selector || selector.includes(',')) return;
    for (const pseudo of ['::before', '::after']) {
      if (!/gradient/.test(style(element, pseudo).backgroundImage)) continue;
      try {
        fades.insertRule(`${selector}${pseudo}{display:none!important}`, fades.cssRules.length);
      } catch {
        continue;
      }
      if (!sheets.includes(fades)) {
        sheets.push(fades);
        adopt();
      }
    }
  }

  function runStep(id, step) {
    if (step.when && !doc.querySelector(step.when)) return;
    const verb = step.do;
    const name = `recipe ${id}: ${verb}${step.sel ? ` ${step.sel}` : ''}`;
    let done = 0;
    if (verb === 'unlock-scroll') {
      for (const element of [doc.documentElement, doc.body]) {
        if (!element) continue;
        element.style.setProperty('overflow', 'auto', 'important');
        if (style(element).position === 'fixed') element.style.setProperty('position', 'static', 'important');
        done++;
      }
    }
    const found = step.sel ? [...doc.querySelectorAll(step.sel)] : [];
    if (found.length) acted.add(step.sel);
    for (const element of verb === 'click' ? found.slice(0, 1) : found) {
      if (verb === 'remove') element.remove();
      else if (verb === 'hide') setHidden(element, mark(name, 'list'));
      else if (verb === 'click') {
        if (!harmless(element)) continue;
        element.click();
      } else if (verb === 'set-attr') element.setAttribute(String(step.name), String(step.value));
      else if (verb === 'remove-attr') element.removeAttribute(String(step.name));
      else if (verb === 'remove-class') element.classList.remove(String(step.class));
      else if (verb === 'set-style') for (const [property, value] of Object.entries(step.style || {})) element.style.setProperty(property, String(value), 'important');
      else if (verb === 'unclamp') unclamp(element, step.sel);
      else if (verb === 'reveal-json') {
        if (!reveal(element, revealed(String(step.from)))) continue;
      } else return;
      done++;
    }
    if (!done) return;
    // Hidden elements are counted by their mark, like any rule's.
    if (verb !== 'hide') applied.set(name, (applied.get(name) || 0) + done);
    soon();
  }

  // The text `from` names: JSON-LD's `articleBody`, or a string at a path in the page's state
  // (`state:__DATA__.article.body`).
  function revealed(from) {
    if (from === 'json-ld') {
      for (const script of doc.querySelectorAll('script[type="application/ld+json"]')) {
        try {
          const body = articleBody(parse(script.textContent), 0);
          if (body) return body;
        } catch {
          // Not JSON: the next one.
        }
      }
      return '';
    }
    if (!from.startsWith('state:')) return '';
    let value = window;
    for (const key of from.slice(6).split('.')) value = value == null ? undefined : value[key];
    return typeof value === 'string' ? value : '';
  }

  function articleBody(value, depth) {
    if (!value || typeof value !== 'object' || depth > 5) return '';
    if (typeof value.articleBody === 'string') return value.articleBody;
    for (const item of Object.values(value)) {
      const found = articleBody(item, depth + 1);
      if (found) return found;
    }
    return '';
  }

  // Paragraphs of text, never markup: HTML in the text is read for its paragraphs' text only.
  function reveal(element, text) {
    if (!text.trim() || element.textContent.trim().length >= text.trim().length) return false;
    const parts = /<[a-z]/i.test(text)
      ? [...new DOMParser().parseFromString(text, 'text/html').body.querySelectorAll('p, h2, h3, h4, li, blockquote')].map((e) => e.textContent)
      : text.split(/\n+/);
    const paragraphs = parts.map((part) => part.trim()).filter(Boolean).map((part) => {
      const p = doc.createElement('p');
      p.textContent = part;
      return p;
    });
    if (!paragraphs.length) return false;
    element.replaceChildren(...paragraphs);
    return true;
  }

  // -----------------------------------------------------------------------------------------
  // Classes and ids, for the generic rules they call for.

  const seen = new Set(); // classes ('.x') and ids ('#x') seen in the page
  let classes = [];
  let ids = []; // seen, not yet sent

  function note(element) {
    if (generic === false) return;
    const id = element.id;
    if (typeof id === 'string' && id && !seen.has(`#${id}`)) {
      seen.add(`#${id}`);
      ids.push(id);
    }
    const names = element.classList;
    for (let i = 0; names && i < names.length; i++) {
      if (!seen.has(`.${names[i]}`)) {
        seen.add(`.${names[i]}`);
        classes.push(names[i]);
      }
    }
  }

  function noteAll(root) {
    note(root);
    const found = root.querySelectorAll('[id],[class]');
    for (let i = 0; i < found.length; i++) note(found[i]);
  }

  // In pieces: the app takes a few thousand names a message.
  function flush() {
    while (generic && (classes.length || ids.length)) {
      send(stringify({ t: 'names', classes: classes.splice(0, 2000), ids: ids.splice(0, 2000) }));
    }
  }

  // -----------------------------------------------------------------------------------------

  // Global Privacy Control, which the engine does not have: `navigator.globalPrivacyControl`, as
  // the `Sec-GPC: 1` that Shield sends with every page and frame says. (ponytail: not in workers.)
  if (!('globalPrivacyControl' in Navigator.prototype)) {
    Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', {
      get: () => true,
      configurable: true,
      enumerable: true,
    });
  }

  const observer = new MutationObserver((records) => {
    let added = 0;
    for (const record of records) {
      if (record.type === 'attributes') {
        if (record.attributeName === 'src') pending.push(record.target);
        else note(record.target);
      } else {
        for (const node of record.addedNodes) {
          if (node.nodeType !== 1) continue;
          noteAll(node);
          pending.push(node);
          added += 1 + node.getElementsByTagName('*').length;
        }
      }
    }
    flush();
    later();
    soon();
    if (added) grew(added);
  });
  const watching = {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['id', 'class', 'src'],
  };
  observer.observe(doc, watching);

  // -----------------------------------------------------------------------------------------
  // The verifier (station 7, docs/specs/shield.md): probes once the page has settled, two and
  // eight seconds after it loaded, in the top frame, and again after large changes later. What
  // it can fix without a reload it fixes
  // (the mildest step down the ladder), and it tells the app all of it: the app keeps the fixes
  // as the site's recipe and answers missing symbols with stand-ins.

  const missing = new Set(); // what the page's scripts found undefined
  addEventListener(
    'error',
    (event) => {
      const found = /([\w$.]+) is not defined/.exec(String(event.message || ''));
      if (found && missing.size < 20) missing.add(found[1]);
    },
    true,
  );

  let walls = []; // anti-adblock wall phrases, lower case, from the tab's data
  let probes = []; // the site's recipes' probes, from the app's answer
  let verifying = false; // the app said Shield is on here
  let gisting = false; // the app asked for the page gist (D144), once a page

  // The page's own text: what its text nodes hold, scripts and styles left out.
  const NO_TEXT = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE']);
  function textIn(root) {
    let length = 0;
    const walker = doc.createTreeWalker(root, SHOW_TEXT, {
      acceptNode: (node) => (NO_TEXT.has(node.parentElement?.tagName) ? FILTER_REJECT : 1),
    });
    for (let node = walker.nextNode(); node; node = walker.nextNode()) length += node.nodeValue.trim().length;
    return length;
  }

  // Elements Shield hid, each with the rule that did.
  function shieldHidden() {
    return doc.documentElement ? marks(doc.documentElement) : [];
  }

  // Takes a stylesheet rule's hiding back, in every sheet of the agent's.
  function unhideRule(n) {
    const counter = `${MARK} ${n}`;
    for (const sheet of sheets) {
      for (let i = sheet.cssRules.length - 1; i >= 0; i--) {
        if (sheet.cssRules[i].style?.getPropertyValue('counter-reset') === counter) sheet.deleteRule(i);
      }
    }
  }

  // A selector that names only `element`, from its id or classes that do not look generated.
  function stableSelector(element) {
    const plain = (name) => /^[A-Za-z][\w-]{2,40}$/.test(name) && !/\d{4}/.test(name);
    let selector = '';
    if (plain(element.id)) selector = `#${element.id}`;
    else {
      const classes = [...element.classList].filter(plain).slice(0, 2);
      if (classes.length) selector = `${element.tagName.toLowerCase()}.${classes.join('.')}`;
    }
    try {
      return selector && doc.querySelectorAll(selector).length === 1 ? selector : null;
    } catch {
      return null;
    }
  }

  // A fixed or absolute element over most of the page whose text is an anti-adblock wall's.
  function findWall() {
    if (!walls.length || !doc.body) return null;
    const area = innerWidth * innerHeight;
    for (const hit of doc.elementsFromPoint(innerWidth / 2, innerHeight / 2)) {
      for (let e = hit; e && e !== doc.body && e !== doc.documentElement; e = e.parentElement) {
        const position = style(e).position;
        if (position !== 'fixed' && position !== 'absolute') continue;
        const box = e.getBoundingClientRect();
        if (box.width * box.height < area * 0.5) continue;
        const text = (e.innerText || '').toLowerCase();
        if (text.length < 3000 && walls.some((phrase) => text.includes(phrase))) return e;
      }
    }
    return null;
  }

  // Something fixed over the middle of the page (a dialog the user may have opened).
  function covered() {
    for (const hit of doc.elementsFromPoint(innerWidth / 2, innerHeight / 2)) {
      if (pinnedAncestor(hit)) return true;
    }
    return false;
  }

  function probe({ expect, sel, chars }) {
    try {
      // An AI fix's fingerprint (Upkeep, D98): on the page, hidden or not, or a step acted on it.
      if (expect === 'match') return acted.has(sel) || doc.querySelector(sel) !== null;
      const found = [...doc.querySelectorAll(sel)].filter((e) => e.checkVisibility());
      if (expect === 'absent') return found.length === 0;
      if (expect === 'present') return found.length > 0;
      if (expect === 'min-text') return found.some((e) => (e.innerText || '').length >= chars);
    } catch {
      // A selector the engine cannot read fails its probe.
    }
    return false;
  }

  function health() {
    const body = doc.body;
    if (!verifying || !body) return;
    const fixes = [];
    // 1. Content Shield hid: an element holding most of the page's text is not an ad.
    const total = textIn(body);
    for (const [element, n] of shieldHidden()) {
      const length = textIn(element);
      if (length < 1500 || length < total * 0.4) continue;
      if (changed.has(element)) undo(element);
      else unhideRule(n);
      fixes.push({ fix: 'unhide', rule: rules[n], kind: kinds[n] });
    }
    // 2. An anti-adblock wall over the page: hidden, and the page let scroll.
    const wall = findWall();
    if (wall) {
      setHidden(wall, mark('verifier: anti-adblock wall', 'verifier'));
      unlockScroll();
      fixes.push({ fix: 'wall', sel: stableSelector(wall) });
    }
    // 3. A page that cannot scroll, with nothing over it.
    const tall = doc.documentElement.scrollHeight > innerHeight * 1.2;
    const locked = [doc.documentElement, body].some((e) => style(e).overflowY === 'hidden');
    if (!wall && tall && locked && !covered()) {
      unlockScroll();
      fixes.push({ fix: 'unlock' });
    }
    const failed = probes.filter((p) => !probe(p)).map((p) => `${p.expect} ${p.sel}`);
    const gist = gisting ? gistOf(body) : '';
    if (gist) gisting = false;
    send(stringify({ t: 'health', text: textIn(body), total, fixes, missing: [...missing], failed, status: documentStatus(), gist }));
    lastLook = clock();
    if (fixes.length) soon();
  }

  // The page gist (D144), for the AI's history search: the drawn text of the page's article or
  // main element (the body if it has neither), its whitespace made single spaces, cut short.
  // The app bounds it again.
  function gistOf(body) {
    const main = doc.querySelector('article, main, [role=main]') || body;
    return (main.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 1000);
  }

  // The HTTP status the page's own document came back with (0: unknown). An error is the app's
  // to judge: it knows whether Shield changed the document's address.
  function documentStatus() {
    try {
      return performance.getEntriesByType('navigation')[0]?.responseStatus || 0;
    } catch {
      return 0;
    }
  }

  // The probes again after large changes later in the page's life (an app's next view, an
  // endless feed, a wall that comes late): once a few hundred elements came in since the last
  // look, at least two seconds after the first of them and five after the last look, at most
  // ten times a page. They take the same mild steps; none reloads (the app judges an automatic
  // recipe's trial on a page's first look only).
  let settled = false; // the first two looks are done
  let grown = 0; // elements added since the last look
  let lookTimer = 0;
  let laterLooks = 0;
  let lastLook = 0;
  function grew(count) {
    if (!verifying || !settled || laterLooks >= 10) return;
    grown += count;
    if (grown < 300 || lookTimer) return;
    lookTimer = setTimeout(() => {
      lookTimer = 0;
      grown = 0;
      laterLooks++;
      health();
    }, Math.max(2000, lastLook + 5000 - clock()));
  }

  function startVerifier(answer) {
    verifying = !!answer.verify && topFrame;
    probes = Array.isArray(answer.probes) ? answer.probes.slice(0, 40) : [];
    gisting = verifying && !!answer.gist;
    if (!verifying) return;
    const settle = () => {
      setTimeout(health, 2000);
      setTimeout(() => {
        health();
        settled = true;
      }, 8000);
    };
    if (doc.readyState === 'complete') settle();
    else addEventListener('load', settle, { once: true });
  }

  // -----------------------------------------------------------------------------------------
  // The player guard (docs/specs/shield.md, YouTube): where the site's pack recipe names a
  // player, the agent watches its ad state. While it shows an ad, the video is muted and run
  // to its end, and a skip button pressed when one shows; after it, the sound comes back as it
  // was. A video an ad-blocker dialog paused plays again once the dialog is hidden. The pack
  // says where to look; nothing here names a site.

  let guarded = null; // the pack's selectors
  let inAd = false;
  let mutedBefore = false;
  let wallSeen = false;

  function guardTick() {
    let player = null;
    try {
      player = doc.querySelector(guarded.player);
    } catch {
      return;
    }
    const video = player?.querySelector(guarded.video) || null;
    let ad = false;
    try {
      ad = !!player && player.matches(guarded.ad);
    } catch {
      return;
    }
    if (ad && video) {
      if (!inAd) {
        inAd = true;
        mutedBefore = video.muted;
        applied.set('guard: an ad the player played', (applied.get('guard: an ad the player played') || 0) + 1);
        soon();
      }
      video.muted = true;
      if (Number.isFinite(video.duration) && video.duration > 0 && video.currentTime < video.duration - 0.25) {
        video.currentTime = video.duration;
      }
      for (const selector of guarded.skip || []) {
        const skip = doc.querySelector(selector);
        if (skip?.checkVisibility()) skip.click();
      }
    } else if (inAd) {
      inAd = false;
      if (video) video.muted = mutedBefore;
    }
    // A dialog that paused the video, hidden by the pack's rules: playback goes on.
    const wall = guarded.wall ? doc.querySelector(guarded.wall) : null;
    if (wall && !wallSeen && video?.paused && !ad) {
      wallSeen = true;
      video.play().catch(() => {});
      applied.set('guard: playback resumed after the ad-blocker dialog', 1);
      soon();
    }
    if (!wall) wallSeen = false;
  }

  function startGuard(guard) {
    if (!guard || typeof guard.player !== 'string' || typeof guard.video !== 'string' || typeof guard.ad !== 'string') return;
    guarded = guard;
    setInterval(guardTick, 250);
  }

  // -----------------------------------------------------------------------------------------
  // SponsorBlock (docs/specs/shield.md, YouTube): where the app's answer names a player, the
  // agent asks the app for the playing video's segments (the app looks them up by a hash prefix
  // and picks them out, D32), marks them on the progress bar, and skips those of a category set
  // to skip as playback enters them, with a note that says so and an Undo; a segment of another
  // category gets a Skip button while it plays. A segment the user seeks into, or undoes, plays:
  // the way back (rule 7). Each skip goes in the ledger. The pack says where to look; nothing
  // here names a site.

  const VIDEO_ID = /^[A-Za-z0-9_-]{11}$/;
  let sb = null; // the pack's part: where the video's id is, the player's parts, the categories
  let sbId = ''; // the video whose segments are asked for or known
  let sbSegments = []; // { category, start, end, skip, label, color }
  let sbExempt = new Set(); // segments the user chose to watch
  let sbAsks = 0;
  let sbMarks = null; // the marks, in the progress bar
  let sbMarksFor = '';
  let sbNote = null; // the note and its button, in the player
  let sbNoteTimer = 0;
  const sbVideos = new WeakSet(); // the videos listened to

  function videoId() {
    let url;
    try {
      url = new URL(location.href);
    } catch {
      return '';
    }
    for (const key of sb.query) {
      const id = url.searchParams.get(key);
      if (id) return id;
    }
    const parts = url.pathname.split('/');
    return sb.paths.includes(parts[1]) ? parts[2] || '' : '';
  }

  function sbPlayer() {
    try {
      const player = doc.querySelector(sb.player);
      return { player, video: player?.querySelector(sb.video) || null, ad: !!player?.matches(sb.ad) };
    } catch {
      return { player: null, video: null, ad: false };
    }
  }

  function askSegments() {
    if (VIDEO_ID.test(sbId)) send(stringify({ t: 'segments', id: sbId }));
  }

  // The app's answer: the video's segments, or a word to ask again while it looks them up.
  function gotSegments(answer) {
    if (answer.id !== sbId) return;
    if (answer.wait) {
      if (++sbAsks < 30) setTimeout(() => answer.id === sbId && askSegments(), 500);
      return;
    }
    const categories = new Map(sb.categories.map((c) => [c.id, c]));
    const segments = Array.isArray(answer.segments) ? answer.segments : [];
    sbSegments = segments.flatMap(([category, start, end]) => {
      const c = categories.get(category);
      return c && start < end ? [{ category, start, end, skip: c.skip === true, label: String(c.label), color: String(c.color) }] : [];
    });
    sbMarksFor = '';
    sbTick();
  }

  function sbTick() {
    if (!sb) return;
    const id = videoId();
    if (id !== sbId) {
      sbId = id;
      sbSegments = [];
      sbExempt = new Set();
      sbAsks = 0;
      sbMarksFor = '';
      showNote(null);
      askSegments();
    }
    const { player, video, ad } = sbPlayer();
    if (video && !sbVideos.has(video)) {
      sbVideos.add(video);
      video.addEventListener('timeupdate', () => sbPlayed(video));
      // At a seek's start, with the time it goes to (its `timeupdate` comes before `seeked`).
      video.addEventListener('seeking', () => sbSought(video));
    }
    drawMarks(player, video, ad);
  }

  // Where the user seeks into a segment, it plays; one already undone stays so.
  function sbSought(video) {
    if (!sb) return;
    const t = video.currentTime;
    sbExempt = new Set(sbSegments.filter((s) => s.start <= t && t < s.end && (t > s.start + 0.5 || sbExempt.has(s))));
  }

  // ponytail: checked at each `timeupdate` (four times a second), so up to a quarter second of
  // a segment plays; a timer set to its start if that shows.
  function sbPlayed(video) {
    if (!sb) return;
    const { video: playing, ad } = sbPlayer();
    if (video !== playing || ad || video.seeking) return;
    const t = video.currentTime;
    for (const s of sbExempt) if (!(s.start <= t && t < s.end)) sbExempt.delete(s);
    const here = sbSegments.find((s) => s.start <= t && t < s.end && !sbExempt.has(s));
    if (!here) {
      if (sbNote?.segment) showNote(null);
      return;
    }
    if (here.skip) {
      // To its end; one that runs to the video's end ends the video.
      video.currentTime = Math.min(here.end, video.duration || here.end);
      const skipped = { t: 'skipped', category: here.category, start: here.start, end: here.end };
      send(stringify(skipped));
      // Undone, the skip leaves the ledger: the segment plays.
      showNote(`Skipped: ${here.label}`, 'Undo', () => {
        sbExempt.add(here);
        video.currentTime = here.start;
        send(stringify({ ...skipped, undone: true }));
      });
    } else if (sbNote?.segment !== here) {
      showNote(here.label, 'Skip', () => {
        video.currentTime = here.end;
      }, here);
    }
  }

  function drawMarks(player, video, ad) {
    let bar = null;
    try {
      bar = player?.querySelector(sb.bar) || null;
    } catch {
      // No bar to draw on.
    }
    const duration = video?.duration;
    const key = `${sbId} ${duration} ${ad}`;
    if (sbMarksFor === key && (sbMarks ? sbMarks.parentNode === bar : true)) return;
    sbMarksFor = key;
    sbMarks?.remove();
    sbMarks = null;
    // While an ad plays, the bar is the ad's.
    if (!bar || ad || !sbSegments.length || !(duration > 0)) return;
    sbMarks = doc.createElement('div');
    sbMarks.style.cssText = 'position:absolute;left:0;top:0;width:100%;height:100%;pointer-events:none;z-index:40';
    for (const s of sbSegments) {
      const mark = doc.createElement('div');
      const left = Math.min(100, (s.start / duration) * 100);
      const width = Math.max(0.3, Math.min(100 - left, ((s.end - s.start) / duration) * 100));
      mark.style.cssText = `position:absolute;top:0;height:100%;left:${left}%;width:${width}%;opacity:.8`;
      mark.style.background = s.color;
      sbMarks.append(mark);
    }
    bar.append(sbMarks);
  }

  // The note over the player: what was skipped and Undo, or a segment and Skip, with the credit.
  // In a closed root of its own, out of the page's styles and this agent's own rules.
  function showNote(text, action, act, segment = null) {
    clearTimeout(sbNoteTimer);
    if (!text) {
      sbNote?.host.remove();
      sbNote = null;
      return;
    }
    const { player } = sbPlayer();
    if (!player) return;
    if (!sbNote) {
      const host = doc.createElement('div');
      host.style.cssText = 'position:absolute;right:12px;bottom:64px;z-index:1000';
      // The player would take a click on the note as one on the video.
      for (const type of ['click', 'dblclick', 'mousedown', 'mouseup', 'pointerdown', 'pointerup']) {
        host.addEventListener(type, (event) => event.stopPropagation());
      }
      const root = attachShadow.call(host, { mode: 'closed' });
      const sheet = new Sheet();
      sheet.replaceSync(
        '.box{display:flex;gap:8px;align-items:center;background:rgba(20,20,20,.85);color:#fff;font:13px/1.3 system-ui,sans-serif;padding:6px 8px;border-radius:6px}' +
          'button{font:inherit;color:#fff;background:#444;border:1px solid #888;border-radius:4px;padding:2px 10px;cursor:pointer}' +
          '.credit{opacity:.65;font-size:11px}',
      );
      root.adoptedStyleSheets = [sheet];
      const box = doc.createElement('div');
      box.className = 'box';
      const label = doc.createElement('span');
      const button = doc.createElement('button');
      button.type = 'button';
      const credit = doc.createElement('span');
      credit.className = 'credit';
      credit.textContent = 'SponsorBlock';
      box.append(label, button, credit);
      root.append(box);
      sbNote = { host, label, button, act: null, segment: null };
      button.addEventListener('click', () => {
        const act = sbNote?.act;
        showNote(null);
        act?.();
      });
    }
    if (sbNote.host.parentNode !== player) player.append(sbNote.host);
    sbNote.label.textContent = text;
    sbNote.button.textContent = action;
    sbNote.act = act;
    sbNote.segment = segment;
    if (!segment) sbNoteTimer = setTimeout(() => showNote(null), 6000);
  }

  // Again on a later answer to `start`: paused, it stops and takes its marks and note away.
  function startSponsorBlock(pack) {
    const ok =
      pack &&
      Array.isArray(pack.query) &&
      Array.isArray(pack.paths) &&
      Array.isArray(pack.categories) &&
      [pack.player, pack.video, pack.ad, pack.bar].every((s) => typeof s === 'string');
    const first = !sb;
    sb = ok ? pack : null;
    sbId = '';
    sbSegments = [];
    sbMarks?.remove();
    sbMarks = null;
    showNote(null);
    if (!sb) return;
    if (first) setInterval(sbTick, 500);
    sbTick();
  }

  // Stand-ins the app found for scripts the page missed: run here, by the engine.
  const stood = new Set(); // stand-ins run here: each once, however often the app names it
  function loadStandIns(names) {
    for (const name of names.slice(0, 10)) {
      if (stood.has(name)) continue;
      stood.add(name);
      try {
        load(`standin:${name}`);
        applied.set(`verifier: stand-in ${name}`, 1);
      } catch {
        // No such stand-in: nothing to run.
      }
    }
    soon();
  }

  // The scriptlets the engine ran here before the agent: each once, for the ledger.
  try {
    for (const name of ran ? parse(ran) : []) applied.set(String(name), 1);
    soon();
  } catch {
    // Nothing ran.
  }
  try {
    const given = parse(data);
    start(given.hide);
    startHeuristics(given.heuristics);
    consentTables = given.consent || consentTables;
    walls = (given.walls || []).map((phrase) => String(phrase).toLowerCase());
  } catch {
    // No data: the answer to `start` brings the rules.
  }
  send(stringify({ t: 'start' }));

  // Bounce tracking (docs/specs/personas.md, D49): the user's first click or key on the page,
  // in its top frame, says the user used the site: it is no bounce.
  if (window === window.top) {
    const touched = (event) => {
      if (!event.isTrusted) return;
      removeEventListener('pointerdown', touched, true);
      removeEventListener('keydown', touched, true);
      send(stringify({ t: 'touched' }));
    };
    addEventListener('pointerdown', touched, true);
    addEventListener('keydown', touched, true);
  }

  // Scroll position (D147): the top frame tells the app where its page is scrolled, a second
  // after scrolling stops, for the shelf and sessions; and a restored page goes back there once
  // it has loaded, unless its address names a place (a fragment) or it is no longer at the top
  // (the user, or the page, scrolled first). Never a frame's: frames are not restored.
  let scrollTimer = 0;
  const sendScroll = () => send(stringify({ t: 'scroll', x: Math.round(scrollX), y: Math.round(scrollY) }));
  if (topFrame) {
    addEventListener('scroll', () => {
      clearTimeout(scrollTimer);
      scrollTimer = setTimeout(sendScroll, 1000);
    }, { passive: true });
  }
  function restoreScroll(at) {
    const [x, y] = at.map(Number);
    const go = () => {
      if (!location.hash && !scrollX && !scrollY) scrollTo(x, y);
    };
    if (doc.readyState === 'complete') go();
    else addEventListener('load', go, { once: true });
  }

  // The page translator (D177): the language the top frame's page is in, told once it loaded
  // when the app asks; the translator itself is the app's library, loaded on its first message.
  let translator = null;
  function startLang() {
    const tell = () => {
      const main = doc.querySelector('article, main, [role=main]') || doc.body;
      const text = (main?.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 1500);
      send(stringify({ t: 'lang', lang: doc.documentElement.lang || '', text }));
    };
    if (doc.readyState === 'complete') setTimeout(tell, 1000);
    else addEventListener('load', () => setTimeout(tell, 1000), { once: true });
  }

  return function receive(message) {
    const answer = parse(message);
    if (answer.tr) {
      if (topFrame) {
        translator ??= load('translate')(send);
        translator(answer.tr);
      }
      return;
    }
    if (Array.isArray(answer.standins)) {
      loadStandIns(answer.standins);
      return;
    }
    if (answer.sb) {
      if (sb) gotSegments(answer.sb);
      return;
    }
    if (answer.generic === undefined) {
      hide(answer.hide || []);
      return;
    }
    // The answer to `start`: the frame's rules replace those it started with.
    if (topFrame && Array.isArray(answer.scroll)) restoreScroll(answer.scroll);
    start(answer.hide);
    generic = answer.generic;
    startProcedural(answer.procedural);
    if (answer.consent) startConsent();
    runRecipes(answer.steps);
    startVerifier(answer);
    if (answer.lang && topFrame) startLang();
    startGuard(answer.guard);
    startSponsorBlock(answer.sponsorblock);
    if (generic) {
      labelling = labels.size > 0;
      // What the page had before the agent ran, if anything, is looked at too.
      if (doc.documentElement) {
        noteAll(doc.documentElement);
        pending.push(doc.documentElement);
      }
      flush();
      later();
    } else {
      // No generic rules here (`$generichide`), or Shield is paused: no heuristics either.
      heuristics.replaceSync('');
      undoKinds('heuristic', 'gap');
      seen.clear();
      classes = [];
      ids = [];
      if (!firstSelectors.length && !procedural.length) {
        observer.disconnect(); // nothing to do here
        idle = true;
      }
    }
  };
})
