// The shell's popups (D146): the pane the app names, under the button that opened it. The app
// sends this page the shell's state too (renegade.dispatch) and places the window once the page
// has said its pane's size. Esc, a click anywhere else, or an action that is done closes it.

const $ = (id) => document.getElementById(id);
let tabs = [];
let personas = [];
let accounts = {};
let shield = null;
let identity = null;
let forge = null;
let hint = null;
let signInAs = null;
// What the nudge card says (D152), or none.
let nudge = null;
// The pane showing ('shield', 'report', 'persona', 'site', 'scrub', 'nudge'), or none.
let pane = null;

async function call(command, body = {}) {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
}

const active = () => tabs.find((tab) => tab.active);
const personaOf = (tab) => personas.find((p) => p.id === tab?.persona);
const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
// A burner's name says it is one.
const name = (persona) => (persona.burner ? `⚡ ${persona.label}` : persona.label);

function element(tag, className, text) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

function size(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

const panes = {
  shield: $('shield-panel'),
  report: $('report-form'),
  persona: $('persona-panel'),
  site: $('site-card'),
  scrub: $('scrub-panel'),
  nudge: $('nudge-card'),
};
const close = () => call('closePanel');

// The window is as big as the pane: say its size whenever it changes, and once per pane shown
// (the same size twice is still news to a window that moved).
function sayIt() {
  const shown = panes[pane];
  if (shown) call('panelSize', { width: shown.offsetWidth, height: shown.offsetHeight });
}
const resized = new ResizeObserver(sayIt);
Object.values(panes).forEach((p) => resized.observe(p));

// What each pane needs, and what has the keyboard when it opens.
const needs = { shield: () => shield, report: () => shield, site: () => shield, scrub: () => shield, persona: () => personaOf(active()), nudge: () => nudge };
const first = {
  shield: () => $('pause-page'),
  report: () => $('report-note'),
  persona: () => $('persona-list').querySelector('button'),
  site: () => $('site-persona'),
  scrub: () => panes.scrub.querySelector('input'),
  nudge: () => $('nudge-go'),
};

// Another pane: shown and filled, then measured.
function showPane(next) {
  pane = next;
  for (const [key, node] of Object.entries(panes)) node.hidden = key !== pane;
  if (!pane) return;
  if (pane === 'shield') panelFor = '';
  if (pane === 'report') setText($('report-status'), '');
  if (pane === 'site') openSiteCard();
  if (pane === 'scrub') openScrubPanel();
  if (pane === 'nudge') openNudge();
  render();
  // In with a short fade (none under reduced motion: base.css's --slow is 0 then).
  const node = panes[pane];
  node.classList.remove('in');
  void node.offsetWidth;
  node.classList.add('in');
  first[pane]()?.focus();
  requestAnimationFrame(sayIt);
}

function render() {
  if (!pane) return;
  if (!needs[pane]()) {
    // The page under it is no longer one this pane is about (a new tab, a renegade:// page).
    call('closePanel', { blurred: true });
    return;
  }
  // The nudge card is filled when it opens and needs nothing of the shell's state.
  if (pane === 'nudge') return;
  renderPanel();
  renderPersonas();
  renderSiteCard();
  renderHints();
  // A report is about a web page: the same pages Shield works on.
  setText($('report-site'), shield.site);
}

// --- Shield ----------------------------------------------------------------------------------

let panelFor = ''; // the tab and counts the lists show

function listRows(details, rows, summary) {
  const [head, list] = details.children;
  setText(head, summary);
  details.hidden = rows.length === 0;
  list.replaceChildren(
    ...rows.map(([what, count]) => {
      const row = element('li', '');
      row.title = what;
      row.append(element('span', '', what), element('span', '', String(count)));
      return row;
    }),
  );
}

async function refreshPanel() {
  const tab = active();
  if (pane !== 'shield' || !tab || !shield) return;
  const key = `${tab.id}/${tab.blocked}/${tab.hidden}/${tab.banner}/${shield.paused}/${shield.pagePaused}`;
  if (key === panelFor) return;
  panelFor = key;
  const lists = await call('shieldPanel');
  if (lists.error || panelFor !== key) return;
  const requests = lists.requests.map((r) => [r.what === 'standIn' ? `${r.host} (stand-in)` : r.host, r.count]);
  listRows($('panel-requests'), requests, `${plural(tab.blocked, 'request', 'requests')} blocked`);
  const hidden = lists.hidden.map((h) => [h.rule, h.count]);
  listRows($('panel-hidden'), hidden, `${plural(tab.hidden, 'element', 'elements')} hidden or changed`);
  let summary = '';
  if (shield.paused || shield.pagePaused) summary = 'Paused: nothing is blocked or hidden here.';
  else if (!tab.blocked && !tab.hidden) summary = 'Nothing blocked or hidden yet.';
  else if (lists.framesStopped) summary = `${plural(lists.framesStopped, 'hidden ad frame', 'hidden ad frames')} stopped from loading.`;
  else if (lists.notKept) summary = "Lists name the page's first 2,000 requests.";
  setText($('panel-summary'), summary);
  // Cookie Monster: what it did with the page's cookie banner, the top frame's first.
  const said = {
    refused: (cmp) => `Cookie banner refused (${cmp}).`,
    checked: (cmp) => `Cookie banner refused and checked (${cmp}).`,
    hidden: (cmp) => `Cookie banner hidden: it had no way to refuse (${cmp}). Hiding gives no consent.`,
    failed: (cmp) => `Cookie banner not refused (${cmp}). Pause Shield to answer it yourself.`,
  };
  const banner = lists.consent?.find((c) => said[c.outcome]);
  const who = (cmp) => (cmp === 'generic' ? 'no rule knew it' : cmp);
  setText($('panel-consent'), banner ? said[banner.outcome](who(banner.cmp)) : '');
}

function renderPanel() {
  if (pane !== 'shield') return;
  setText($('panel-site'), shield.site);
  setText($('pause-page'), shield.pagePaused ? 'Resume on this page' : 'Pause on this page');
  setText($('pause-site'), shield.paused ? `Resume on ${shield.site}` : `Pause on ${shield.site}`);
  // Paused on the site, the page's own switch changes nothing.
  $('pause-page').disabled = shield.paused;
  // Forge (layer 4): the AI writes a fix for this site. Reforge (layer 5): the page rebuilt in
  // Renegade's own layout, with the site's extractor or one the AI writes.
  $('panel-forge').hidden = !forge?.ai;
  $('panel-reforge').hidden = !forge?.rebuild;
  $('panel-forge').disabled = $('panel-reforge').disabled = Boolean(forge?.busy);
  // Where the page goes, said before it is sent (AGENTS.md rule 9).
  $('forge-to').hidden = !forge?.ai;
  setText($('forge-to'), forge?.ai ? `Fix with AI sends this page's outline and requests to ${forge.to}; an AI rebuild sends its outline.` : '');
  // Upkeep (D98): the site's AI fix stopped working; the buttons above ask again.
  const drifted = forge?.drifted && (forge.ai || forge.rebuild) ? "This site's fix stopped working. Fix it again?" : null;
  const status = forge?.site === shield.site ? forge.status : drifted;
  $('forge-status').hidden = !status;
  setText($('forge-status'), status ?? '');
  refreshPanel();
}
$('pause-page').addEventListener('click', () => call('pauseShield', { scope: 'page', paused: !shield?.pagePaused }));
$('pause-site').addEventListener('click', () => call('pauseShield', { scope: 'site', paused: !shield?.paused }));
$('panel-forge').addEventListener('click', () => call('forge'));
$('panel-reforge').addEventListener('click', () => call('reforge'));
$('panel-report').addEventListener('click', () => call('panel', { pane: 'report' }));

// With AI off, a hint (D106): Enable, Don't show again. With AI on, Forge's offer (D107);
// where the page can be rebuilt, Reforge's (D109).
function renderHints() {
  for (const line of document.querySelectorAll('.ai-hint')) {
    line.hidden = !hint;
    setText(line.firstElementChild, hint?.text ?? '');
    const offer = { fix: hint?.forge, rebuild: hint?.rebuild };
    for (const part of line.querySelectorAll('[data-answer], .sep')) {
      const answer = part.dataset.answer;
      part.hidden = answer in offer ? !offer[answer] : Boolean(hint?.forge || hint?.rebuild);
    }
    for (const button of line.querySelectorAll('[data-answer="fix"], [data-answer="rebuild"]')) button.disabled = Boolean(forge?.busy);
  }
}
for (const button of document.querySelectorAll('.ai-hint button')) {
  button.addEventListener('click', () => call('hint', { answer: button.dataset.answer }));
}

// --- Report ----------------------------------------------------------------------------------

const reportForm = panes.report;
const reportNote = $('report-note');
reportForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const kind = reportForm.elements.kind.value;
  const reply = await call('report', { kind, note: reportNote.value });
  if (reply.error) {
    setText($('report-status'), `Not saved: ${reply.error}.`);
    return;
  }
  reportNote.value = '';
  setText($('report-status'), `Saved in ${reply.folder}. It stays on this computer.`);
});

// --- Personas --------------------------------------------------------------------------------

function renderPersonas() {
  if (pane !== 'persona') return;
  const persona = personaOf(active());
  renderCard();
  $('persona-edit').hidden = persona.burner;
  const heading = $('persona-heading');
  heading.replaceChildren(shield ? 'On ' : 'This tab');
  if (shield) heading.append(element('span', '', shield.site));
  // Personas signed in on this site first, by their account: that is what the user knows.
  const ordered = [...personas].sort((a, b) => (b.id in accounts) - (a.id in accounts));
  const focused = document.activeElement?.dataset.persona;
  $('persona-list').replaceChildren(
    ...ordered.map((p) => {
      const item = element('li', '');
      const button = element('button', '');
      button.type = 'button';
      button.dataset.persona = p.id;
      button.style.setProperty('--persona', p.colour);
      if (p.id === persona.id) button.setAttribute('aria-current', 'true');
      const account = accounts[p.id];
      // The persona's symbol where it has one (D158), else its colour dot.
      const symbol = p.burner ? '' : p.symbol;
      const mark = symbol ? element('span', 'persona-symbol', symbol) : element('span', 'persona-dot');
      button.append(mark, element('span', 'persona-name', account || name(p)));
      const who = account ? (name(p) !== account ? name(p) : '') : p.label !== p.character ? p.character : '';
      if (who) button.append(element('span', 'persona-who', who));
      button.title = p.id === persona.id ? 'This tab' : `Load this page as ${p.label}`;
      button.addEventListener('click', (event) => {
        if (p.id === persona.id && !event.shiftKey) return;
        call('persona', { persona: p.id, newTab: event.shiftKey });
        close();
      });
      item.append(button);
      return item;
    }),
  );
  // Rebuilt by a state update: the keyboard stays on its row.
  if (focused) $('persona-list').querySelector(`[data-persona="${CSS.escape(focused)}"]`)?.focus();
}

// The identity card (docs/specs/personas.md, "What the user sees").
function renderCard() {
  const card = $('identity-card');
  card.hidden = !identity;
  if (!identity) return;
  setText($('card-site'), identity.site);
  setText($('card-who'), `${identity.character} of ${identity.home}`);
  const device = [identity.browser, `${identity.cores} cores`, identity.gpu ? identity.gpu : 'the real graphics card'];
  setText($('card-device'), device.join(' · '));
  const truth = identity.truth;
  setText(
    $('card-truth'),
    truth
      ? `Told the truth: ${truth}.`
      : identity.offer
        ? 'This site checks what your machine can do. Tell it the truth?'
        : 'Everything else it may read about your machine is made up.',
  );
  if (truth) $('card-scope').value = truth;
  $('card-scope').hidden = !!truth;
  setText($('card-truth-button'), truth ? 'Make it up again' : 'Tell the truth');
}
$('card-truth-button').addEventListener('click', () => {
  call('truth', { scope: identity?.truth ? null : $('card-scope').value });
});
for (const [id, burner] of [['persona-new', false], ['persona-burner', true]]) {
  $(id).addEventListener('click', (event) => {
    call('newPersona', { burner, newTab: event.shiftKey });
    close();
  });
}

// A burner's identity is not editable (D158): the button shows for the others.
$('persona-edit').addEventListener('click', () => {
  call('openSettings', { section: `persona-${personaOf(active()).id}` });
  close();
});

// --- Scrub -----------------------------------------------------------------------------------

const scrubPanel = panes.scrub;
const scrubStatus = $('scrub-status');
// The presets' boxes, as the app's presets clear them (crates/renegade-app/src/scrub.rs).
const presets = {
  devRefresh: ['storage', 'serviceWorkers'],
  signOut: ['cookies'],
  forgetSite: ['storage', 'serviceWorkers', 'cookies', 'siteFixes', 'history'],
};
// The presets the user saved: { name: what }.
let savedPresets = {};
function choosePreset(preset) {
  const saved = savedPresets[preset];
  for (const box of scrubPanel.querySelectorAll('input[type=checkbox][name]')) {
    box.checked = saved ? Boolean(saved[box.name]) : presets[preset].includes(box.name);
  }
}
// The preset buttons, the saved ones with a × that deletes them, and the rules' choices of preset.
function showPresets(saved, rule) {
  savedPresets = Object.fromEntries(saved.map((p) => [p.name, p.what]));
  const row = $('scrub-presets');
  row.querySelectorAll('.saved').forEach((node) => node.remove());
  for (const { name: preset } of saved) {
    const use = element('button', 'saved', preset);
    use.type = 'button';
    use.addEventListener('click', () => choosePreset(preset));
    const remove = element('button', 'saved', '×');
    remove.type = 'button';
    remove.title = `Delete the preset ${preset}`;
    remove.setAttribute('aria-label', remove.title);
    remove.addEventListener('click', async () => {
      await call('deletePreset', { name: preset });
      loadScrub();
    });
    row.append(use, remove);
  }
  const names = [['devRefresh', 'Dev refresh'], ['signOut', 'Sign out'], ['forgetSite', 'Forget site'], ...saved.map((p) => [p.name, p.name])];
  const fill = (select, firstName, chosen) => {
    select.replaceChildren(new Option(firstName, ''), ...names.map(([value, label]) => new Option(label, value)));
    select.value = chosen ?? '';
  };
  fill($('scrub-rule-default'), 'Dev refresh', rule?.default);
  fill($('scrub-rule-close'), 'Nothing', rule?.onClose);
  $('scrub-rule-never-cache').checked = Boolean(rule?.neverCache);
  $('scrub-rule-keep-nothing').checked = Boolean(rule?.keepNothing);
}
async function saveRule() {
  const rule = {
    default: $('scrub-rule-default').value,
    onClose: $('scrub-rule-close').value,
    neverCache: $('scrub-rule-never-cache').checked,
    keepNothing: $('scrub-rule-keep-nothing').checked,
  };
  await call('scrubRule', { site: $('scrub-site').textContent, rule });
  setText(scrubStatus, 'Rules saved for this site.');
}
for (const id of ['scrub-rule-default', 'scrub-rule-close', 'scrub-rule-never-cache', 'scrub-rule-keep-nothing']) {
  $(id).addEventListener('change', saveRule);
}
// The site, its presets and rules; the storage's size follows (scrubSizes).
async function loadScrub() {
  const reply = await call('scrubPanel');
  setText($('scrub-site'), reply.site || '');
  showPresets(reply.presets ?? [], reply.rule);
}
function openScrubPanel() {
  choosePreset('devRefresh');
  setText(scrubStatus, '');
  setText($('scrub-size'), '');
  loadScrub();
}
$('scrub-save-preset').addEventListener('click', async () => {
  const what = {};
  for (const box of scrubPanel.querySelectorAll('input[type=checkbox][name]')) what[box.name] = box.checked;
  const reply = await call('savePreset', { name: $('scrub-preset-name').value, what });
  setText(scrubStatus, reply.error ? `Not saved: ${reply.error}.` : 'Preset saved.');
  if (!reply.error) $('scrub-preset-name').value = '';
  loadScrub();
});
for (const button of scrubPanel.querySelectorAll('[data-preset]')) {
  button.addEventListener('click', () => choosePreset(button.dataset.preset));
}
scrubPanel.addEventListener('submit', async (event) => {
  event.preventDefault();
  const what = {};
  for (const box of scrubPanel.querySelectorAll('input[type=checkbox][name]')) what[box.name] = box.checked;
  const where = scrubPanel.elements.where.value;
  const reply = await call('scrub', { what, scope: scrubPanel.elements.scope.value, where });
  const skipped = reply.skipped?.length ? ` Not in ${reply.skipped.join(', ')}: no tab open there.` : '';
  setText(scrubStatus, reply.error ? `Not scrubbed: ${reply.error}.` : `Scrubbed. The page loads again.${skipped}`);
});

// --- The site card ---------------------------------------------------------------------------

// The site's fixes and saved usernames ({ site, fixes, logins }), fetched when the card opens.
let siteData = null;
async function loadSiteCard() {
  const reply = await call('siteCard');
  siteData = reply.error ? null : reply;
  renderSiteCard();
}
function openSiteCard() {
  siteData = null;
  setText($('site-status'), '');
  setText($('site-data'), '');
  call('scrubPanel');
  loadSiteCard();
}
function renderSiteCard() {
  if (pane !== 'site') return;
  const tab = active();
  // Another site came into the tab: its own fixes, logins and storage.
  if (siteData && siteData.site !== shield.site) openSiteCard();
  setText($('site-name'), shield.site);
  const persona = personaOf(tab);
  setText($('site-who'), identity ? `${identity.character} of ${identity.home}` : persona ? name(persona) : '');
  const device = identity ? [identity.browser, `${identity.cores} cores`, identity.gpu || 'the real graphics card'] : [];
  if (tab?.account) device.unshift(`Signed in as ${tab.account}`);
  setText($('site-device'), device.join(' · '));
  const select = $('site-persona');
  const options = personas.map((p) => `${p.id}=${name(p)}`).join('|');
  if (select.dataset.options !== options) {
    select.dataset.options = options;
    select.replaceChildren(...personas.map((p) => new Option(name(p), p.id)));
  }
  if (persona) select.value = persona.id;
  $('site-truth').hidden = !identity;
  setText($('site-truth'), identity?.truth ? 'Make it up again' : 'Tell the truth');
  $('site-truth').title = identity?.truth
    ? `Told the truth: ${identity.truth}.`
    : 'Tell this site your real hardware. The persona switcher has the other choices.';
  const paused = shield.paused || shield.pagePaused;
  setText(
    $('site-shield'),
    paused
      ? `Paused on ${shield.paused ? 'this site' : 'this page'}.`
      : `${plural(tab?.blocked ?? 0, 'request', 'requests')} blocked, ${plural(tab?.hidden ?? 0, 'element', 'elements')} hidden.`,
  );
  setText($('site-pause'), shield.paused ? 'Resume' : 'Pause');
  $('site-pause').title = `${shield.paused ? 'Resume' : 'Pause'} Shield on ${shield.site}`;
  $('site-forge').hidden = !forge?.ai;
  $('site-reforge').hidden = !forge?.rebuild;
  $('site-forge').disabled = $('site-reforge').disabled = Boolean(forge?.busy);
  $('site-sign-in').hidden = !signInAs;
  if (signInAs) setText($('site-sign-in'), `Sign in as ${signInAs}`);
  const fixes = siteData?.fixes ?? [];
  $('site-fixes').replaceChildren(...(fixes.length ? fixes.map(fixRow) : [element('li', 'small', siteData ? 'None.' : '')]));
  const logins = siteData?.logins ?? [];
  $('site-logins').replaceChildren(
    ...(logins.length ? logins.map((user) => element('li', '', user || '(no username)')) : [element('li', 'small', siteData ? 'None saved.' : '')]),
  );
}
// A fix: what it is against and an on switch, Roll back when an older version is kept, Edit.
function fixRow(fix) {
  const row = element('li', '');
  const label = element('label', '');
  const on = element('input', 'switch');
  on.type = 'checkbox';
  on.checked = fix.on;
  on.addEventListener('change', () => fixAction('setRecipe', { id: fix.id, on: on.checked }));
  const what = fix.purpose.length ? fix.purpose.join(', ') : 'fix';
  const text = `${what} · v${fix.version}${fix.drifted ? ' · stopped working' : ''}`;
  label.append(on, element('span', '', text));
  label.title = `${text}\n${fix.id}`;
  row.append(label);
  if (fix.older) {
    const back = element('button', '', 'Roll back');
    back.type = 'button';
    back.addEventListener('click', () => fixAction('rollBackRecipe', { id: fix.id }));
    row.append(back);
  }
  const edit = element('button', '', 'Edit');
  edit.type = 'button';
  edit.addEventListener('click', () => {
    call('openSettings', { section: 'recipes' });
    close();
  });
  row.append(edit);
  return row;
}
async function fixAction(command, body) {
  const reply = await call(command, body);
  setText($('site-status'), reply.error ? `Not done: ${reply.error}.` : 'Done. It applies from the next load.');
  loadSiteCard();
}
const siteScrubbed = (reply) => setText($('site-status'), reply.error ? `Not scrubbed: ${reply.error}.` : 'Scrubbed. The page loads again.');
$('site-persona').addEventListener('change', (event) => call('persona', { persona: event.target.value }));
$('site-truth').addEventListener('click', () => call('truth', { scope: identity?.truth ? null : 'hardware' }));
$('site-burner').addEventListener('click', () => {
  call('newPersona', { burner: true });
  close();
});
$('site-pause').addEventListener('click', () => call('pauseShield', { scope: 'site', paused: !shield?.paused }));
$('site-forge').addEventListener('click', () => call('forge'));
$('site-reforge').addEventListener('click', () => call('reforge'));
$('site-shield-more').addEventListener('click', () => call('panel', { pane: 'shield' }));
$('site-scrub').addEventListener('click', async () => siteScrubbed(await call('scrub', { preset: 'button' })));
$('site-sign-out').addEventListener('click', async () => siteScrubbed(await call('scrub', { preset: 'signOut' })));
$('site-scrub-more').addEventListener('click', () => call('panel', { pane: 'scrub' }));
$('site-sign-in').addEventListener('click', () => {
  call('signInAs');
  close();
});
$('site-manage-logins').addEventListener('click', () => {
  call('openSettings', { section: 's-vault' });
  close();
});

// --- The nudge card ----------------------------------------------------------------------------

function openNudge() {
  setText($('nudge-body'), nudge.message
    ?? `${nudge.product} costs money every month. ${nudge.alternative} is free, open source, and yours to keep.`);
  setText($('nudge-go'), `Take me to ${nudge.alternative}`);
  setText($('nudge-continue'), `Continue to ${nudge.host}`);
  setText($('nudge-never-label'), `Don't ask again for ${nudge.product}`);
  $('nudge-never').checked = false;
}

const answerNudge = (answer) => call('nudge', { answer, never: $('nudge-never').checked });
$('nudge-go').addEventListener('click', () => answerNudge('go'));
$('nudge-continue').addEventListener('click', () => answerNudge('continue'));

// --- Closing ---------------------------------------------------------------------------------

document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && pane) {
    event.preventDefault();
    close();
  }
});
// A click anywhere else (the page, the shell, another program) took the keyboard: the panel goes,
// and the keyboard stays where the click put it.
window.addEventListener('blur', () => {
  if (pane) call('closePanel', { blurred: true });
});
// Shown again: in again.
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible' && pane) {
    panes[pane].classList.remove('in');
    void panes[pane].offsetWidth;
    panes[pane].classList.add('in');
  }
});

function take(state) {
  tabs = state.tabs ?? tabs;
  personas = state.personas ?? personas;
  accounts = state.accounts ?? {};
  shield = state.shield ?? null;
  identity = state.identity ?? null;
  forge = state.forge ?? null;
  hint = state.hint ?? null;
  signInAs = state.signInAs ?? null;
}

window.renegade = {
  dispatch(event) {
    if (event.type === 'state') {
      take(event);
      render();
    } else if (event.type === 'pane') {
      nudge = event.nudge ?? null;
      showPane(event.pane);
    } else if (event.type === 'scrubSizes') {
      setText($('scrub-size'), `(${size(event.storage)})`);
      setText($('site-data'), `Storage ${size(event.storage)}`);
    }
  },
};

call('panelReady').then((state) => {
  take(state);
  nudge = state.nudge ?? null;
  showPane(state.pane ?? null);
});
