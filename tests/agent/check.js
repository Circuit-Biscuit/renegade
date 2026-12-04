// Runs Shield's page agent (crates/renegade-shield/src/agent.js) on index.html, or banner.html,
// with rules of its own and the consent pack's autoconsent, plays the app's part, and checks what
// the agent did. The result is on the page and in its title: "PASS" or "FAIL <n>". See README.md.

const $ = (id) => document.getElementById(id);
const sent = [];
const shown = (id) => {
  const element = $(id);
  return element !== null && element.isConnected && element.checkVisibility();
};
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const css = (selector) => [{ type: 'css-selector', arg: selector }];
const results = [];
function check(what, ok) {
  results.push([what, ok]);
}

// The cookies the banners set, from an earlier run, go first.
for (const name of ['cmplz_banner-status', 'cmplz_accepted', 'banner_ok']) document.cookie = `${name}=; max-age=0; path=/`;

// autoconsent as the app builds it for the agent (renegade_shield::consent::library).
const runtime = await (await fetch('../../packs/consent/autoconsent.js')).text();
const consentRules = await (await fetch('../../packs/consent/rules.json')).text();
const library =
  '(() => {\nconst module = { exports: {} };\n' +
  `(function (module, exports) {\n${runtime}\n})(module, module.exports);\n` +
  'const lib = module.exports;\n' +
  `return { AutoConsent: lib.default, filterCompactRules: lib.filterCompactRules, rules: ${consentRules} };\n})()`;
const loaded = [];
const load = (name) => {
  loaded.push(name);
  if (name.startsWith('standin:')) return undefined; // the engine's stand-ins: not here
  if (name !== 'consent') throw new Error('no such library');
  return (0, eval)(library);
};

// As renegade_shield::agent::SCRIPT is.
const source = await (await fetch('../../crates/renegade-shield/src/agent.js')).text();
// The agent is an expression: a function of `send`, the tab's data and `load`. Named as the
// engine names it, so its own frames in a call stack are not a web page's.
const agent = (0, eval)(`${source}
//# sourceURL=renegade://agent/agent.js`);
const consentTables = { frames: [], words: ['cookie', 'consent'] };

if (document.body.dataset.check === 'banner') {
  // A banner no rule knows, with no button to refuse: the last resort hides it.
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify({ hide: [], consent: consentTables }), load);
  receive(JSON.stringify({ hide: [], generic: true, procedural: [], consent: true }));
  check('the banner shows at first', shown('banner'));
  await pause(8000);
  check('the last resort hides it', !shown('banner'));
  check('its only button, "OK", was never clicked', !document.cookie.includes('banner_ok=1'));
  check('the page scrolls again', getComputedStyle(document.body).overflowY !== 'hidden');
  check('the app hears it was hidden, by no rule', sent.some((m) => m.t === 'consent' && m.cmp === 'generic' && m.outcome === 'hidden'));
  check('a fixed header with a link stays', shown('header'));
} else if (document.body.dataset.check === 'shadow') {
  // Web components: what the lists hide, the agent hides inside their open roots too.
  const showsIn = (root, id) => {
    const element = root.getElementById(id);
    return element !== null && element.isConnected && element.checkVisibility();
  };
  const data = { hide: ['.shadow-ad'], heuristics: { frameSizes: [], labels: ['Advertisement'], clicks: [] }, consent: consentTables };
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify(data), load);
  const procedural = [{ selector: [...css('.promo'), { type: 'has-text', arg: 'Sponsored' }] }];
  receive(JSON.stringify({ hide: ['.shadow-ad'], generic: true, procedural, consent: true }));
  // Components the page builds once the agent runs.
  const component = (mode, html) => {
    const host = document.createElement('div');
    const root = host.attachShadow({ mode });
    root.innerHTML = html;
    document.body.append(host);
    return root;
  };
  const open = component('open', '<div class="shadow-ad" id="ad">An ad</div><p id="story">A story</p><div class="promo" id="promo">Sponsored</div><div id="label">Advertisement</div><div class="shadow-named" id="named">A class only a generic rule names</div>');
  const closed = component('closed', '<div class="shadow-ad" id="ad">An ad in a closed root</div>');
  // Sets its own stylesheets right after attaching its root, as Lit does.
  const lit = (() => {
    const host = document.createElement('div');
    const root = host.attachShadow({ mode: 'open' });
    const own = new CSSStyleSheet();
    own.replaceSync('p { color: green; }');
    root.adoptedStyleSheets = [own];
    root.innerHTML = '<div class="shadow-ad" id="ad">An ad</div><p id="text">Its text</p>';
    document.body.append(host);
    return root;
  })();
  const outer = component('open', '<div id="inner-host"></div>');
  const inner = outer.getElementById('inner-host').attachShadow({ mode: 'open' });
  inner.innerHTML = '<div class="shadow-ad" id="ad">An ad in a root inside a root</div>';
  // A cookie banner no rule knows, fixed, inside a component's root, with only "OK", its text
  // and button a component further down (as iubenda's are); neither root's stylesheet nor a
  // closed panel is its text.
  const banner = component('open', `<style>${'.x { color: red; } '.repeat(200)}</style><div id="banner" style="position: fixed; left: 0; right: 0; bottom: 0; padding: 12px; background: #ffd"><div id="content"></div></div>`);
  const content = banner.getElementById('content').attachShadow({ mode: 'open' });
  content.innerHTML = `<style>${'.y { color: blue; } '.repeat(200)}</style><p>This site uses cookies. <button type="button" id="ok">OK</button></p><div hidden>${'Every partner, listed. '.repeat(200)}</div>`;
  content.getElementById('ok').addEventListener('click', () => (window.bannerOk = true));
  const declared = $('declared').shadowRoot;

  await pause(50);
  check("a list's rule hides in a root a script attaches", !showsIn(open, 'ad') && showsIn(open, 'story'));
  check('and in one whose component sets its own stylesheets after attaching it', !showsIn(lit, 'ad') && showsIn(lit, 'text'));
  check('and in a root inside a root', !showsIn(inner, 'ad'));
  check('a closed root is left alone', showsIn(closed, 'ad'));
  await pause(300); // a pass
  check("and in a root the page's HTML declares", declared !== null && !showsIn(declared, 'declared-ad') && showsIn(declared, 'declared-story'));
  check('a procedural rule hides in a root', !showsIn(open, 'promo'));
  check('an ad label in a root is hidden', !showsIn(open, 'label'));
  const names = sent.filter((m) => m.t === 'names').flatMap((m) => m.classes);
  check('it sends the classes used in roots', names.includes('shadow-named'));
  receive(JSON.stringify({ hide: ['.shadow-named'] }));
  check('a generic rule for a class hides in a root', !showsIn(open, 'named'));
  await pause(1500); // the survey
  const ledger = sent.filter((m) => m.t === 'hidden').pop();
  const rules = new Map(ledger?.rules ?? []);
  check('the ledger counts what was hidden in open roots, and only there', rules.get('.shadow-ad') === 4 && rules.has('.promo:has-text(Sponsored)') && rules.has('heuristic: label "Advertisement"'));
  check('the banner shows at first', showsIn(banner, 'banner'));
  await pause(6000);
  check("the last resort hides a banner whose text is two components down", !showsIn(banner, 'banner'));
  check('its only button, "OK", was never clicked', window.bannerOk === undefined);
  check('the page scrolls again', getComputedStyle(document.body).overflowY !== 'hidden');
  check('the app hears it was hidden, by no rule', sent.some((m) => m.t === 'consent' && m.cmp === 'generic' && m.outcome === 'hidden'));
} else if (document.body.dataset.check === 'guard') {
  // The pack's selectors, as a site's recipe gives them.
  const guard = { player: '.video-player', ad: '.ad-showing', video: 'video', skip: ['.skip-ad'], wall: '.blocker-dialog' };
  const video = $('video');
  // From memory, so that it can be sought (the check's server answers no byte ranges).
  video.src = URL.createObjectURL(await (await fetch('../../ui/pages/video.webm')).blob());
  await new Promise((resolve) => video.addEventListener('loadedmetadata', resolve, { once: true }));
  video.muted = false;
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify({ hide: [] }), load);
  receive(JSON.stringify({ hide: [], generic: false, procedural: [], consent: false, steps: [], verify: false, probes: [], guard }));
  await pause(500);
  check('the ad is muted', video.muted === true);
  check('the ad is run to its end', video.duration > 0 && video.currentTime >= video.duration - 0.3);
  await pause(800);
  check('the skip button is pressed once it shows', window.skipped === true);
  await pause(400);
  check('the sound comes back as it was after the ad', video.muted === false);
  // A dialog the site raises pauses the video; once it is there (and hidden), playback goes on.
  video.muted = true;
  video.currentTime = 0;
  video.pause();
  const dialog = document.createElement('div');
  dialog.className = 'blocker-dialog';
  document.body.append(dialog);
  await pause(600);
  check('playback resumes after the ad-blocker dialog', !video.paused);
  await pause(1200);
  const ledger = sent.filter((m) => m.t === 'hidden').pop();
  const rules = new Map(ledger?.rules || []);
  check('the ledger counts the ad and the resumed playback', rules.get('guard: an ad the player played') === 1 && rules.get('guard: playback resumed after the ad-blocker dialog') === 1);
} else if (document.body.dataset.check === 'sponsorblock') {
  // The pack's part, as the app gives it; the video's id in the page's address.
  const pack = {
    query: ['v'],
    paths: ['embed'],
    player: '.video-player',
    video: 'video',
    ad: '.ad-showing',
    bar: '.bar',
    categories: [
      { id: 'sponsor', label: 'Sponsor', color: '#00d400', skip: true },
      { id: 'intro', label: 'Intro', color: '#00ffff', skip: false },
    ],
  };
  history.replaceState(null, '', '?v=rnGdTest001');
  const video = $('video');
  video.src = URL.createObjectURL(await (await fetch('../../ui/pages/video.webm')).blob());
  await new Promise((resolve) => video.addEventListener('loadedmetadata', resolve, { once: true }));
  // The note is in a closed root: the check keeps the roots the agent attaches, to read it.
  const closedRoots = [];
  const attach = Element.prototype.attachShadow;
  Element.prototype.attachShadow = function (init) {
    const root = attach.call(this, init);
    closedRoots.push(root);
    return root;
  };
  const until = async (ok, ms) => {
    for (const end = performance.now() + ms; !ok() && performance.now() < end; ) await pause(25);
    return ok();
  };
  const note = () => {
    const host = $('player').lastElementChild;
    const root = closedRoots.find((r) => r.host === host);
    return root?.querySelector('.box')?.textContent || '';
  };
  const asks = () => sent.filter((m) => m.t === 'segments' && m.id === 'rnGdTest001').length;
  const skips = () => sent.filter((m) => m.t === 'skipped' && !m.undone);
  const undos = () => sent.filter((m) => m.t === 'skipped' && m.undone === true);
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify({ hide: [] }), load);
  receive(JSON.stringify({ hide: [], generic: false, procedural: [], consent: false, steps: [], verify: false, probes: [], guard: null, sponsorblock: pack }));
  check("it asks the app for the segments of the video in the page's address", asks() === 1);
  receive(JSON.stringify({ sb: { id: 'rnGdTest001', wait: true } }));
  check('it asks again while the app looks them up', await until(() => asks() === 2, 1500));
  receive(JSON.stringify({ sb: { id: 'rnGdTest001', segments: [['intro', 0, 1], ['sponsor', 1.5, 2.5], ['filler', 3, 3.5]] } }));
  const marks = () => $('bar').firstElementChild?.children.length || 0;
  check('the segments of the categories it has are marked on the progress bar', marks() === 2);
  video.currentTime = 0;
  await video.play();
  check('a segment not set to skip gets a Skip button', await until(() => note().startsWith('Intro') && note().includes('Skip'), 1000));
  check('and is not skipped', skips().length === 0);
  check('a sponsor read is skipped as playback enters it', await until(() => skips().length === 1, 3000) && video.currentTime >= 2.4);
  const skip = skips()[0];
  check('the skip goes to the ledger', skip?.category === 'sponsor' && skip.start === 1.5 && skip.end === 2.5);
  check('a note says what was skipped, with Undo and the credit', note().startsWith('Skipped: Sponsor') && note().includes('Undo') && note().includes('SponsorBlock'));
  const undo = closedRoots.find((r) => r.host === $('player').lastElementChild)?.querySelector('button');
  undo?.click();
  check('Undo goes back to the segment', video.currentTime >= 1.4 && video.currentTime < 2);
  const undo1 = undos()[0];
  check('Undo takes the skip out of the ledger', undos().length === 1 && undo1.category === 'sponsor' && undo1.start === 1.5 && undo1.end === 2.5);
  await until(() => video.currentTime > 2.55 || video.ended, 3000);
  check('and it plays', skips().length === 1 && video.currentTime > 2.55);
  // While the player shows an ad, the bar and the time are the ad's.
  video.pause();
  $('player').classList.add('ad-showing');
  check('no marks while an ad plays', await until(() => marks() === 0, 1000));
  video.currentTime = 1.2;
  await video.play();
  await until(() => video.currentTime > 2.2 || video.ended, 2000);
  check('and nothing skipped', skips().length === 1);
  video.pause();
  $('player').classList.remove('ad-showing');
  check('the marks come back after the ad', await until(() => marks() === 2, 1000));
  // Paused: the answer to `start` takes it all back.
  receive(JSON.stringify({ hide: [], generic: false, procedural: [], consent: false, sponsorblock: null }));
  check('paused: no marks', marks() === 0);
} else if (document.body.dataset.check === 'verifier') {
  // A list's rule hides the article; the app's answer turns the verifier on, with a probe.
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify({ hide: ['.article-body'], walls: ['ad blocker'] }), load);
  receive(JSON.stringify({ hide: ['.article-body'], generic: true, procedural: [], consent: false, steps: [], verify: true, probes: [{ expect: 'present', sel: '#article' }, { expect: 'present', sel: '#no-such-thing' }] }));
  check('the article is hidden at first', !shown('article'));
  await pause(4500);
  const health = sent.find((m) => m.t === 'health');
  check('the verifier reports once the page settled', !!health);
  check("it shows what a list hid that held the page's text", shown('article') && health?.fixes.some((f) => f.fix === 'unhide' && f.rule === '.article-body' && f.kind === 'list'));
  check('it hides the anti-adblock wall and names it', !shown('adblock-wall') && health?.fixes.some((f) => f.fix === 'wall' && f.sel === '#adblock-wall'));
  check('the page scrolls again', getComputedStyle(document.body).overflowY !== 'hidden');
  check('it names what the page missed', health?.missing.includes('ga'));
  check("it runs the recipes' probes", health?.failed.length === 1 && health.failed[0] === 'present #no-such-thing');
  // The app answers with a stand-in: the agent runs it through the engine.
  receive(JSON.stringify({ standins: ['google-analytics_analytics.js'] }));
  check('it runs a stand-in the app names', loaded.includes('standin:google-analytics_analytics.js'));
  receive(JSON.stringify({ standins: ['google-analytics_analytics.js'] }));
  check('a stand-in runs once, however often the app names it', loaded.filter((name) => name === 'standin:google-analytics_analytics.js').length === 1);
  check('it says how the document came back', health?.status === 200);
  // Later in the page's life: a feed's next few hundred items, and a wall that comes with them.
  await pause(4500); // past the second look, eight seconds after load
  const looks = sent.filter((m) => m.t === 'health').length;
  const feed = document.createElement('div');
  for (let i = 0; i < 320; i++) feed.append(Object.assign(document.createElement('p'), { textContent: `Item ${i}` }));
  const late = Object.assign(document.createElement('div'), { id: 'late-wall', textContent: 'Please turn off your ad blocker to read on.' });
  late.style.cssText = 'position: fixed; inset: 0; background: #fff; z-index: 10';
  document.body.append(feed, late);
  await pause(5000);
  const later = sent.filter((m) => m.t === 'health');
  check('it looks again after large changes later', later.length === looks + 1);
  check('and hides a wall that came late', !shown('late-wall') && later.at(-1)?.fixes.some((f) => f.fix === 'wall'));
} else if (document.body.dataset.check === 'restricted') {
  // A page whose content is for subscribers (D179): a recipe's steps, the verifier's wall and
  // scroll fixes, none of them run; a gate over the page stays, whatever else it says.
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify({ hide: [], walls: ['ad blocker'], gates: ['subscribe to continue'] }), load);
  const steps = [
    { do: 'remove', sel: '#gate' },
    { do: 'unlock-scroll' },
    { do: 'unclamp', sel: '#clamped' },
  ];
  receive(JSON.stringify({ hide: [], generic: false, procedural: [], consent: false, steps: [{ id: 'user:check.example:1', site: 'check.example', steps }], verify: true, probes: [] }));
  await pause(4500);
  const health = sent.find((m) => m.t === 'health');
  check('the verifier reports', !!health);
  check('no recipe step removes the gate', shown('gate'));
  check('no recipe step unclamps the article', getComputedStyle($('clamped')).maxHeight !== 'none');
  check('the verifier hides no wall and unlocks nothing', health?.fixes.length === 0 && getComputedStyle(document.body).overflowY === 'hidden');
} else if (document.body.dataset.check === 'reinsert') {
  // A list's rule hides the ad; the page's script keeps putting new ones in.
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify({ hide: ['.reinserted-ad'] }), load);
  receive(JSON.stringify({ hide: ['.reinserted-ad'], generic: true, procedural: [], consent: false, steps: [] }));
  const script = document.createElement('script');
  script.src = 'reinsert.js';
  document.body.append(script);
  check('nothing is watched or named at first', !sent.some((m) => m.t === 'reinsert'));
  await pause(6000);
  const named = sent.filter((m) => m.t === 'reinsert');
  check('the script that puts the ad back is named, once', named.length === 1 && named[0].rule === '.reinserted-ad' && named[0].scripts.length === 1 && named[0].scripts[0].endsWith('/tests/agent/reinsert.js'));
  check('the ads stay hidden meanwhile', [...document.querySelectorAll('.reinserted-ad')].every((e) => !e.checkVisibility()));
} else if (document.body.dataset.check === 'recipe') {
  // A recipe's steps, as the app gives them to a frame of its site.
  const id = 'user:check.example:1';
  const steps = [
    { do: 'remove', sel: '#overlay' },
    { do: 'unlock-scroll' },
    { do: 'remove-class', sel: 'body', class: 'no-scroll' },
    { do: 'unclamp', sel: '#clamped' },
    { do: 'set-style', sel: '.fade', style: { 'mask-image': 'none' } },
    { do: 'set-attr', sel: '.teaser', name: 'hidden', value: '' },
    { do: 'remove-attr', sel: '#article', name: 'oncopy' },
    { do: 'hide', sel: '.box', when: '.overlay-flag' },
    { do: 'hide', sel: '.box2', when: '.absent' },
    { do: 'click', sel: '#reject' },
    { do: 'click', sel: '#leave' },
    { do: 'click', sel: '#send' },
    { do: 'wait', sel: '#late', ms: 3000 },
    { do: 'remove', sel: '#late' },
  ];
  // What the engine says it ran before the agent: the site's scriptlets.
  const ran = JSON.stringify(['scriptlet: set-constant("adsEnabled", "false")']);
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify({ hide: [] }), load, ran);
  receive(JSON.stringify({ hide: [], generic: false, procedural: [], consent: false, steps: [{ id, site: 'check.example', steps }] }));
  check('remove: the overlay is gone', $('overlay') === null);
  check('unlock-scroll and remove-class: the page scrolls', getComputedStyle(document.body).overflowY !== 'hidden' && !document.body.classList.contains('no-scroll'));
  check('unclamp: the article is whole', getComputedStyle($('clamped')).maxHeight === 'none');
  check('set-style', getComputedStyle($('fade')).maskImage === 'none');
  check('set-attr hidden', !shown('teaser'));
  check('remove-attr', !$('article').hasAttribute('oncopy'));
  check('hide, when its condition matches', !shown('box'));
  check('no hide when its condition does not match', shown('box2'));
  check('click: the button was pressed', window.rejected === true);
  check('no click on a link that leaves the page', window.leftPage === undefined);
  check('no click that submits a form', window.submitted === undefined);
  await pause(1000);
  check('wait, then the late element is removed', $('late') === null);
  await pause(1500);
  const ledger = sent.filter((m) => m.t === 'hidden').pop();
  const rules = new Map(ledger?.rules || []);
  check('the ledger names each step by its recipe', rules.get(`recipe ${id}: remove #overlay`) === 1 && rules.get(`recipe ${id}: hide .box`) === 1 && rules.get(`recipe ${id}: remove #late`) === 1);
  check('the ledger leaves out steps that did nothing', !rules.has(`recipe ${id}: hide .box2`) && !rules.has(`recipe ${id}: click #leave`));
  check('the ledger names the scriptlets that ran, without counting them as elements', rules.get('scriptlet: set-constant("adsEnabled", "false")') === 1 && ledger.elements === [...rules].filter(([name]) => !name.startsWith('scriptlet: ')).reduce((sum, [, n]) => sum + n, 0));
} else {
  const data = {
    hide: ['.case-generic'],
    heuristics: {
      frameSizes: [[300, 250]],
      labels: ['Advertisement'],
      clicks: ['ads.example/click'],
    },
    consent: consentTables,
  };
  const answer = {
    hide: ['.case-site'],
    generic: true,
    consent: true,
    procedural: [
      { selector: [...css('.story'), { type: 'has-text', arg: 'Sponsored' }] },
      { selector: [...css('.badge'), { type: 'has-text', arg: '/^promo$/i' }, { type: 'upward', arg: '2' }] },
      { selector: css('.remove-me'), action: { type: 'remove' } },
      { selector: css('#attrs'), action: { type: 'remove-attr', arg: 'onclick|data-x' } },
      { selector: css('#attrs'), action: { type: 'remove-class', arg: 'locked' } },
      { selector: css('#styled'), action: { type: 'style', arg: 'overflow: visible !important' } },
      { selector: [...css('.mc'), { type: 'matches-css', arg: 'position: fixed' }] },
      { selector: [...css('.ma'), { type: 'matches-attr', arg: 'data-ad=/^[0-9]+$/' }] },
      { selector: [...css('.xp'), { type: 'xpath', arg: '..' }] },
      { selector: [...css('.mt'), { type: 'min-text-length', arg: '10' }] },
      { selector: [...css('.q'), { type: 'has-text', arg: 'Ad' }, { type: 'css-selector', arg: ' + div' }] },
      { selector: [...css('.mp'), { type: 'matches-path', arg: '/tests/agent' }] },
    ],
  };
  const receive = agent((message) => sent.push(JSON.parse(message)), JSON.stringify(data), load);

  check('asks for its frame\'s rules', sent[0]?.t === 'start');
  check('the generic rules apply at once', !shown('generic'));
  check('heuristics apply at once: a frame in an ad size', !shown('ad-frame'));
  check('a frame in another size stays', shown('other-frame'));
  check('a link through an ad click server is hidden', !shown('click'));
  check('a sponsored link with a picture is hidden', !shown('sponsored-card'));
  check('an inline sponsored link stays', shown('sponsored-inline'));

  receive(JSON.stringify(answer));
  check('the answer replaces the rules the frame started with', shown('generic'));
  check('the site\'s rule hides', !shown('site'));
  const names = sent.find((m) => m.t === 'names');
  check('it sends the classes the page uses', names?.classes.includes('case-named'));
  receive(JSON.stringify({ hide: ['.case-named'] }));
  check('a generic rule for a class hides', !shown('named'));

  await pause(300); // a pass: procedural rules, labels, frames
  check(':has-text() hides the story that has the text', !shown('story-ad') && shown('story'));
  check(':has-text(/re/i):upward(2) hides the ancestor', !shown('promo-box'));
  check(':remove() removes', $('remove-me') === null);
  check(':remove-attr() and :remove-class()', !$('attrs').hasAttribute('onclick') && !$('attrs').hasAttribute('data-x') && !$('attrs').classList.contains('locked'));
  check('a plain :style() rule styles', getComputedStyle($('styled')).overflow === 'visible');
  check(':matches-css()', !shown('fixed') && shown('static'));
  check(':matches-attr() with a regular expression', !shown('attr-ad') && shown('attr-ok'));
  check(':xpath(..) hides the parent', !shown('xp-parent'));
  check(':min-text-length()', !shown('long') && shown('short'));
  check('a selector after an operator: + div', !shown('after-q'));
  check(':matches-path()', !shown('path'));
  check('an ad label is hidden', !shown('label'));
  check('a button with the same text stays', shown('label-button'));
  check('a frame a list rule hides is stopped', $('stopped').src === 'about:blank');

  await pause(1500); // the survey: collapsing and the ledger
  check('a container left empty is collapsed', !$('slot').checkVisibility() && $('slot').style.display === 'none');
  const ledger = sent.filter((m) => m.t === 'hidden').pop();
  const rules = new Map(ledger?.rules ?? []);
  check('the ledger names the rules', rules.get('.case-site') >= 2 && rules.has('.story:has-text(Sponsored)'));
  check('the ledger names heuristics as such', rules.has('heuristic: label "Advertisement"') && rules.has('heuristic: ad-size frame 300x250'));
  check('the ledger names gaps', rules.has('gap: .case-site'));
  check('the ledger counts what was not hidden: removed, styled', rules.get('.remove-me:remove()') === 1 && rules.get('#styled:style(overflow: visible !important)') === 1);
  check('the ledger counts stopped frames', ledger?.frames === 1);

  // Cookie Monster: the platform's own refusal, never its acceptance, then its own test.
  await pause(2500);
  const consent = sent.filter((m) => m.t === 'consent');
  check('the cookie banner is refused (Complianz)', !shown('cmp-banner') && document.cookie.includes('cmplz_banner-status=dismissed'));
  check('"Accept" was never clicked', !document.cookie.includes('cmplz_accepted=1'));
  check('the app hears it refused and checked', consent.some((m) => m.cmp === 'Complianz banner' && m.outcome === 'refused') && consent.some((m) => m.outcome === 'checked'));

  // Paused: the answer to `start` takes everything back.
  receive(JSON.stringify({ hide: [], generic: false, procedural: [], consent: false }));
  check('paused: the site\'s rule no longer hides', shown('site'));
  check('paused: heuristics no longer hide', shown('ad-frame') && shown('label'));
  await pause(1500);
  check('paused: the frame loads again', $('stopped').src.startsWith('https://ads.example/'));
}

const failed = results.filter(([, ok]) => !ok);
for (const [what, ok] of results) {
  const row = document.createElement('li');
  row.className = ok ? 'pass' : 'fail';
  row.textContent = `${ok ? 'pass' : 'FAIL'}: ${what}`;
  $('results').append(row);
}
// What the agent said, for a failure's details.
const said = document.createElement('pre');
said.textContent = sent.map((m) => JSON.stringify(m)).join('\n');
document.body.append(said);
$('summary').textContent = failed.length ? `${failed.length} of ${results.length} failed.` : `All ${results.length} passed.`;
document.title = failed.length ? `FAIL ${failed.length}` : 'PASS';
