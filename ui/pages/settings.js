// renegade://settings: the settings beyond the search engine (choice.js). Only this page's own
// RPC answers (rpc/get, rpc/setStrip, rpc/setTabAgeing, rpc/suggestAgain, rpc/setSuggestions, rpc/setSecureDns, rpc/setSponsorBlock, rpc/setHistory,
// rpc/setList, rpc/updateLists, rpc/setPackUpdates, rpc/setKeepRunning, rpc/setGenerator, rpc/addIdentity, rpc/deleteIdentity, rpc/personas, rpc/drawCharacter, rpc/setCharacter, rpc/vaultState,
// rpc/setMasterPassword, rpc/unlockVault, rpc/lockVault, rpc/importLogins, rpc/exportLogins,
// rpc/vaultHealth, rpc/setBreachCheck, rpc/bookmarks, rpc/deleteBookmark, rpc/importSources, rpc/importBrowser, rpc/storageScan, rpc/storageSites, rpc/storageClear, rpc/shortcuts, rpc/recordShortcut, rpc/resetShortcut, rpc/gestures, rpc/setGestures, rpc/recordGesture, and for site fixes
// rpc/makeDefault, rpc/setTranslate, rpc/deleteTranslateModels, rpc/setNudges, rpc/setNudge, rpc/importRecipe, rpc/setRecipe, rpc/rollBackRecipe, rpc/deleteRecipe).

import { startImports } from './import.js';

const call = async (command, body = {}) => {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
};

// Sections (D122): one shown at a time, the one the address's #hash names or holds (#shortcuts,
// #sites...); #add= and #crx= are the extension install's (extensions.js). First, before any
// await, so the page is laid out even while the RPC answers.
const sectionOf = (element) => element?.closest('main > section');
function showSection() {
  const hash = decodeURIComponent(location.hash.slice(1));
  const target = document.getElementById(/^(add|crx)=/.test(hash) ? 'extensions' : hash);
  const section = sectionOf(target) ?? document.querySelector('main > section');
  for (const each of document.querySelectorAll('main > section')) each.classList.toggle('current', each === section);
  for (const link of document.querySelectorAll('nav.side a')) {
    if (link.getAttribute('href') === `#${section.id}`) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
  }
  const heading = section.querySelector('h2');
  if (target && target !== section && target !== heading) target.scrollIntoView();
  return heading;
}
showSection();
// A section picked in the navigation: the keyboard goes to its heading, so Tab goes on into it.
window.addEventListener('hashchange', () => {
  const heading = showSection();
  heading.tabIndex = -1;
  heading.focus({ preventScroll: true });
});

// Search: every section's rows whose label or hint holds what is typed; a section whose title
// holds it shows whole. "/" goes to the field, Esc empties it.
const find = document.getElementById('settings-find');
const holds = (element, words) => element.textContent.toLowerCase().includes(words);
find.addEventListener('input', () => {
  const words = find.value.trim().toLowerCase();
  document.body.classList.toggle('searching', words !== '');
  let any = false;
  for (const section of document.querySelectorAll('main > section')) {
    const whole = holds(section.querySelector('h2'), words);
    let hit = whole;
    for (const row of section.querySelectorAll('.row')) {
      const match = whole || [...row.querySelectorAll('.label, .hint')].some((e) => holds(e, words));
      row.classList.toggle('miss', !match);
      hit ||= match;
    }
    section.classList.toggle('whole', whole);
    section.classList.toggle('miss', !hit);
    any ||= hit;
  }
  document.getElementById('no-match').hidden = any || !words;
});
find.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && find.value) {
    find.value = '';
    find.dispatchEvent(new Event('input'));
  }
});
document.addEventListener('keydown', (event) => {
  if (event.key === '/' && !event.target.closest('input, textarea, select, [contenteditable]')) {
    event.preventDefault();
    find.focus();
  }
});

const secureDns = document.getElementById('secure-dns');
const status = document.getElementById('privacy-status');
const settings = await call('get');
// Settings › About.
document.getElementById('about-version').textContent = settings.version;
if (settings.repository) {
  const source = document.getElementById('about-source');
  source.href = settings.repository;
  source.textContent = settings.repository.replace(/^https:\/\//, '');
  document.getElementById('about-source-row').hidden = false;
}
secureDns.checked = settings.secureDns;
secureDns.addEventListener('change', async () => {
  const reply = await call('setSecureDns', { on: secureDns.checked });
  status.textContent = reply.ok
    ? `Secure DNS is ${secureDns.checked ? 'on' : 'off'}.`
    : 'Not saved.';
});

// Default browser (D166): Windows lets only its own Settings page choose it. Asked again when
// the user comes back from there.
const makeDefault = document.getElementById('make-default');
function showDefault({ registered, default: isDefault }) {
  document.getElementById('default-browser-hint').textContent = !registered
    ? 'Only installed Renegade can be the default; this copy is not installed.'
    : isDefault ? 'Renegade opens your links.' : 'Links from other apps open in another browser.';
  makeDefault.hidden = !registered || isDefault;
}
showDefault(settings.defaultBrowser);
makeDefault.addEventListener('click', () => call('makeDefault'));
addEventListener('focus', async () => showDefault((await call('get')).defaultBrowser));

const strip = document.getElementById('strip');
const stripStatus = document.getElementById('strip-status');
strip.checked = settings.strip;
strip.addEventListener('change', async () => {
  const reply = await call('setStrip', { on: strip.checked });
  stripStatus.textContent = reply.ok
    ? `New windows have their tabs ${strip.checked ? 'along the top' : 'down the side'}.`
    : 'Not saved.';
});

const theme = document.getElementById('theme');
const themeStatus = document.getElementById('theme-status');
theme.value = settings.theme;
theme.addEventListener('change', async () => {
  const reply = await call('setTheme', { theme: theme.value });
  themeStatus.textContent = reply.ok ? '' : 'Not saved.';
});

// The user stylesheet (D118): shown in its folder, and taken again after an edit.
const userCssStatus = document.getElementById('user-css-status');
if (settings.safeMode) userCssStatus.textContent = 'Off for this start: safe mode.';
for (const [id, command] of [['user-css-show', 'showUserCss'], ['user-css-apply', 'applyUserCss']]) {
  document.getElementById(id).addEventListener('click', async () => {
    const reply = await call(command, {});
    if (reply.error) userCssStatus.textContent = reply.error;
  });
}

// Tab ageing: when a tab is dimmed, and when it goes to the shelf by itself.
const ageingStatus = document.getElementById('ageing-status');
for (const [id, key, value] of [['stale-days', 'staleDays', settings.staleDays], ['shelve-days', 'shelveDays', settings.shelveDays]]) {
  const select = document.getElementById(id);
  select.value = String(value);
  select.addEventListener('change', async () => {
    const reply = await call('setTabAgeing', { [key]: select.value });
    ageingStatus.textContent = reply.ok ? 'Saved.' : 'Not saved.';
  });
}

const suggestions = document.getElementById('suggestions');
const suggestionsStatus = document.getElementById('suggestions-status');
suggestions.checked = settings.suggestions;
suggestions.addEventListener('change', async () => {
  const reply = await call('setSuggestions', { on: suggestions.checked });
  suggestionsStatus.textContent = reply.ok
    ? `Search suggestions are ${suggestions.checked ? 'on' : 'off'}.`
    : 'Not saved.';
});

const historyOn = document.getElementById('history-on');
const historyDays = document.getElementById('history-days');
const historyStatus = document.getElementById('history-status');
historyOn.checked = settings.history.on;
historyDays.value = settings.history.days;
historyOn.addEventListener('change', async () => {
  const reply = await call('setHistory', { on: historyOn.checked });
  historyStatus.textContent = reply.ok
    ? `The history ${historyOn.checked ? 'records the pages you visit' : 'records nothing'}.`
    : 'Not saved.';
});
// Sites never suggested in the address bar, each with a way back.
const neverSites = document.getElementById('never-sites');
function showNever(sites) {
  document.getElementById('never-suggest').hidden = sites.length === 0;
  neverSites.replaceChildren(
    ...sites.map((site) => {
      const item = document.createElement('li');
      const again = document.createElement('button');
      again.type = 'button';
      again.textContent = 'Suggest again';
      again.addEventListener('click', async () => {
        const reply = await call('suggestAgain', { site });
        if (reply.ok) showNever(sites.filter((s) => s !== site));
      });
      item.append(`${site} `, again);
      return item;
    }),
  );
}
showNever(settings.history.never);
historyDays.addEventListener('change', async () => {
  const reply = await call('setHistory', { days: historyDays.value });
  historyStatus.textContent = reply.ok
    ? `Visits are kept for ${historyDays.selectedOptions[0].textContent}.`
    : 'Not saved.';
});
// The vault's suggested passwords: length and character classes, at least one.
const generatorLength = document.getElementById('generator-length');
const generatorClasses = [...document.querySelectorAll('input[name=generator]')];
const generatorStatus = document.getElementById('generator-status');
generatorLength.value = settings.generator.length;
for (const input of generatorClasses) input.checked = settings.generator[input.value];
async function saveGenerator() {
  const body = { length: Number(generatorLength.value) };
  for (const input of generatorClasses) body[input.value] = input.checked;
  const reply = await call('setGenerator', body);
  generatorStatus.textContent = reply.ok
    ? `Suggested passwords: ${body.length} characters.`
    : 'Not saved: a length from 8 to 64, and one kind of character at least.';
}
for (const input of [generatorLength, ...generatorClasses]) input.addEventListener('change', saveGenerator);

// The vault: its state, the master password, unlocking, import, export and health.
const $id = (id) => document.getElementById(id);
async function showVault() {
  const state = await call('vaultState');
  if (state.error) {
    $id('vault-state').textContent = `The vault is not available: ${state.error}.`;
    return;
  }
  $id('vault-state').textContent = state.locked
    ? 'The vault is locked.'
    : `The vault holds ${state.count} logins${state.master ? ', behind a master password' : ''}.`;
  $id('unlock-form').hidden = !state.locked;
  $id('master-current-label').hidden = !state.master;
}
showVault();
$id('unlock-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const reply = await call('unlockVault', { password: $id('unlock-password').value });
  $id('unlock-password').value = '';
  $id('master-status').textContent = reply.ok ? 'Unlocked.' : `Not unlocked: ${reply.error}.`;
  showVault();
});
$id('master-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const fresh = $id('master-new').value;
  const reply = await call('setMasterPassword', { current: $id('master-current').value, new: fresh || null });
  $id('master-current').value = '';
  $id('master-new').value = '';
  $id('master-status').textContent = reply.ok
    ? (fresh ? 'Master password saved.' : 'Master password removed.')
    : `Not saved: ${reply.error}.`;
  showVault();
});
$id('lock-now').addEventListener('click', async () => {
  await call('lockVault');
  showVault();
});
async function exportLogins(kind) {
  const reply = await call('exportLogins', {
    kind, password: $id('export-password').value, passphrase: $id('export-passphrase').value,
  });
  $id('export-password').value = '';
  $id('export-passphrase').value = '';
  $id('export-status').textContent = reply.ok ? `Exported to ${reply.path}.` : `Not exported: ${reply.error}.`;
}
$id('export-form').addEventListener('submit', (event) => {
  event.preventDefault();
  exportLogins('encrypted');
});
$id('export-csv').addEventListener('click', () => exportLogins('csv'));
$id('breach-check').checked = settings.breachCheck;
$id('breach-check').addEventListener('change', async (event) => {
  const reply = await call('setBreachCheck', { on: event.target.checked });
  if (!reply.ok) event.target.checked = !event.target.checked;
});
function showHealth(reply) {
  $id('health').replaceChildren(...reply.rows.map((row) => {
    const item = document.createElement('li');
    const said = [
      row.weak && 'weak',
      row.reused && `also used by ${row.reused} other logins`,
      row.breached && `seen ${row.breached} times in breaches`,
    ];
    item.textContent = `${row.site} (${row.username || 'no username'}): ${said.filter(Boolean).join(', ')}`;
    return item;
  }));
  const breach = reply.breach;
  const checking = breach && breach.pending ? ` Checking breaches for ${breach.pending} more…` : '';
  const failed = breach && breach.failed ? ` ${breach.failed} could not be checked for breaches.` : '';
  $id('health-status').textContent = (reply.rows.length
    ? `${reply.rows.length} of ${reply.count} logins need a new password.`
    : `All ${reply.count} logins have passwords of their own, none weak${breach ? ' or breached' : ''}.`)
    + checking + failed;
}
// Asks again every second while breach ranges come, for a minute at most.
$id('health-check').addEventListener('click', async () => {
  $id('health-check').disabled = true;
  let reply = await call('vaultHealth');
  for (let i = 0; reply.ok && reply.breach && reply.breach.pending && i < 60; i++) {
    showHealth(reply);
    await new Promise((done) => setTimeout(done, 1000));
    reply = await call('vaultHealth', { poll: true });
  }
  $id('health-check').disabled = false;
  if (!reply.ok) {
    $id('health-status').textContent = `Not checked: ${reply.error}.`;
    return;
  }
  showHealth(reply);
});

// The vault's saved details: listed, added, deleted.
const identityList = document.getElementById('identities');
const identityForm = document.getElementById('identity-form');
const identityStatus = document.getElementById('identity-status');
function showIdentities(all) {
  identityList.replaceChildren(
    ...all.map((details) => {
      const item = document.createElement('li');
      const said = [details.given_name, details.family_name, details.email, details.city];
      item.textContent = `${details.label}: ${said.filter(Boolean).join(', ')} `;
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.textContent = 'Delete';
      remove.addEventListener('click', async () => {
        const reply = await call('deleteIdentity', { id: details.id });
        if (reply.ok) showIdentities(reply.identities);
        identityStatus.textContent = reply.ok ? `${details.label} deleted.` : 'Not deleted.';
      });
      item.append(remove);
      return item;
    }),
  );
}
showIdentities(settings.identities);
identityForm.addEventListener('submit', async (event) => {
  event.preventDefault();
  const reply = await call('addIdentity', Object.fromEntries(new FormData(identityForm)));
  if (reply.ok) {
    showIdentities(reply.identities);
    identityForm.reset();
  }
  identityStatus.textContent = reply.ok ? 'Saved.' : `Not saved: ${reply.error}.`;
});

// Settings › Personas (D158): each regular persona's identity, edited, checked by the app,
// regenerated per part or whole. Burners are not listed.
const personaStatus = document.getElementById('persona-status');
// [field, label, what sites see, part Regenerate fills]. `home.x` lives in the character's home.
const identityFields = [
  ['name', 'Name', 'Shown on the identity card. Sites do not read it by themselves.', 'name'],
  ['from', 'Name is from', 'The book, film or game. Only you see it.', 'name'],
  ['home.name', 'Home', 'Sites see it in camera and microphone names.', 'home'],
  ['home.from', 'Home is from', 'Only you see it.', 'home'],
  ['home.standIn', 'Stand-in', 'The real place standing in for the home. Only you see it.', 'home'],
  ['home.latitude', 'Latitude', 'What the location API tells a site you let have it.', 'home'],
  ['home.longitude', 'Longitude', 'Together with the latitude.', 'home'],
  ['home.timeZone', 'Time zone', 'An IANA name that fits the coordinates. For strict mode, not built yet.', 'home'],
];
// The symbol picker (D161): a curated grid that ships with the app (symbols.json), the symbols
// picked lately and those in use first. Every other emoji: Windows' own panel (Win + .) in the
// field. Nothing is fetched from the network. ponytail: no search by name; that needs the
// Unicode names (~200 KB), which Win + . already has.
const symbolSets = await (await fetch('symbols.json')).json();
const RECENT_SYMBOLS = 'renegade.symbols.recent';
const recentSymbols = () => {
  try {
    return JSON.parse(localStorage.getItem(RECENT_SYMBOLS)) ?? [];
  } catch {
    return [];
  }
};
const rememberSymbol = (picked) => {
  try {
    const kept = [picked, ...recentSymbols().filter((s) => s !== picked)].slice(0, 16);
    localStorage.setItem(RECENT_SYMBOLS, JSON.stringify(kept));
  } catch {
    // Storage refused: the picker shows the symbols in use instead.
  }
};
const COLUMNS = 8;
const picker = document.createElement('div');
picker.popover = 'auto';
picker.className = 'symbol-picker';
picker.setAttribute('role', 'dialog');
picker.setAttribute('aria-label', 'Pick a symbol');
document.body.append(picker);
let picking = null; // { input, opener } while the picker is open
picker.addEventListener('toggle', (event) => {
  if (!picking) return;
  picking.opener.setAttribute('aria-expanded', String(event.newState === 'open'));
  if (event.newState === 'closed') {
    picking.input.focus();
    picking = null;
  }
});
function pickSymbol(picked) {
  picking.input.value = picked;
  if (picked) rememberSymbol(picked);
  picker.hidePopover();
}
function openPicker(input, opener) {
  picking = { input, opener };
  const inUse = personaList.map((p) => p.symbol).filter(Boolean);
  const recent = [...new Set([...recentSymbols(), ...inUse])];
  const sets = recent.length ? { Recent: recent, ...symbolSets } : symbolSets;
  const tabs = document.createElement('div');
  tabs.className = 'symbol-sets';
  const grid = document.createElement('div');
  grid.className = 'symbol-grid';
  grid.setAttribute('role', 'group');
  const show = (name) => {
    for (const tab of tabs.children) tab.setAttribute('aria-pressed', String(tab.textContent === name));
    grid.setAttribute('aria-label', name);
    grid.replaceChildren(
      ...sets[name].map((symbol, i) => {
        const cell = document.createElement('button');
        cell.type = 'button';
        cell.textContent = symbol;
        cell.tabIndex = i ? -1 : 0;
        cell.addEventListener('click', () => pickSymbol(symbol));
        return cell;
      }),
    );
  };
  tabs.replaceChildren(
    ...Object.keys(sets).map((name) => {
      const tab = document.createElement('button');
      tab.type = 'button';
      tab.className = 'ghost';
      tab.textContent = name;
      tab.addEventListener('click', () => show(name));
      return tab;
    }),
  );
  // Arrows move in the grid (one stop for Tab), Home and End to its ends.
  grid.addEventListener('keydown', (event) => {
    const cells = [...grid.children];
    const at = cells.indexOf(document.activeElement);
    const step = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -COLUMNS, ArrowDown: COLUMNS, Home: -at, End: cells.length - 1 - at }[event.key];
    if (at < 0 || step === undefined) return;
    event.preventDefault();
    const next = cells[Math.max(0, Math.min(cells.length - 1, at + step))];
    cells[at].tabIndex = -1;
    next.tabIndex = 0;
    next.focus();
  });
  const foot = document.createElement('p');
  foot.className = 'small';
  const none = document.createElement('button');
  none.type = 'button';
  none.className = 'ghost';
  none.textContent = 'No symbol';
  none.addEventListener('click', () => pickSymbol(''));
  foot.append('Any emoji: Win + . in the field.', none);
  picker.replaceChildren(tabs, grid, foot);
  show(Object.keys(sets)[0]);
  const at = opener.getBoundingClientRect();
  picker.style.top = `${at.bottom + 4}px`;
  picker.style.left = `${Math.max(8, Math.min(at.left, innerWidth - 320))}px`;
  picker.showPopover();
  grid.firstElementChild?.focus();
}

const valueOf = (character, field) => field.split('.').reduce((at, key) => at[key], character);
function personaEditor(persona) {
  const box = document.createElement('details');
  box.id = `persona-${persona.id}`;
  const summary = document.createElement('summary');
  summary.textContent = `${persona.symbol ? `${persona.symbol} ` : ''}${persona.label}: ${persona.character.name} of ${persona.character.home.name}`;
  summary.style.borderLeft = `3px solid ${persona.colour}`;
  summary.style.paddingLeft = '6px';
  const form = document.createElement('form');
  const fields = document.createElement('fieldset');
  fields.className = 'identity';
  const inputs = {};
  // The symbol: only the user sees it, before each of the persona's tabs (D158).
  const symbolLabel = document.createElement('label');
  const symbol = document.createElement('input');
  symbol.value = persona.symbol;
  symbol.maxLength = 16;
  symbol.size = 4;
  symbol.autocomplete = 'off';
  symbol.placeholder = '🦊';
  const pickButton = document.createElement('button');
  pickButton.type = 'button';
  pickButton.textContent = 'Pick';
  pickButton.setAttribute('aria-haspopup', 'dialog');
  pickButton.setAttribute('aria-expanded', 'false');
  pickButton.addEventListener('click', () => openPicker(symbol, pickButton));
  const symbolRow = document.createElement('span');
  symbolRow.className = 'symbol-field';
  symbolRow.append(symbol, pickButton);
  const symbolHint = document.createElement('span');
  symbolHint.className = 'hint';
  symbolHint.textContent = 'Before its tabs; only you see it. Empty: the colour stripe.';
  symbolLabel.append('Symbol', symbolRow, symbolHint);
  fields.append(symbolLabel);
  for (const [field, label, hint] of identityFields) {
    const wrap = document.createElement('label');
    const input = document.createElement('input');
    input.required = true;
    input.autocomplete = 'off';
    if (field.endsWith('itude')) {
      input.type = 'number';
      input.step = 'any';
      input.min = field.endsWith('latitude') ? -90 : -180;
      input.max = -input.min;
    } else input.maxLength = 100;
    input.value = valueOf(persona.character, field);
    inputs[field] = input;
    const said = document.createElement('span');
    said.className = 'hint';
    said.textContent = hint;
    wrap.append(label, input, said);
    fields.append(wrap);
  }
  const fill = (character, part) => {
    for (const [field, , , of] of identityFields) {
      if (!part || of === part) inputs[field].value = valueOf(character, field);
    }
  };
  const actions = document.createElement('p');
  actions.className = 'fields';
  const button = (text, part) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = text;
    b.addEventListener('click', async () => {
      const reply = await call('drawCharacter');
      if (reply.character) fill(reply.character, part);
      personaStatus.textContent = reply.error ?? 'Regenerated. Save to keep it.';
    });
    return b;
  };
  const save = document.createElement('button');
  save.type = 'submit';
  save.className = 'primary';
  save.textContent = 'Save';
  actions.append(save, button('Regenerate name', 'name'), button('Regenerate home', 'home'), button('Regenerate all'));
  form.append(fields, actions);
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const text = (field) => inputs[field].value.trim();
    const character = {
      name: text('name'),
      from: text('from'),
      home: {
        name: text('home.name'),
        from: text('home.from'),
        standIn: text('home.standIn'),
        latitude: Number(inputs['home.latitude'].value),
        longitude: Number(inputs['home.longitude'].value),
        timeZone: text('home.timeZone'),
      },
    };
    const reply = await call('setCharacter', { persona: persona.id, character, symbol: symbol.value.trim() });
    if (reply.ok) {
      persona.character = character;
      persona.symbol = symbol.value.trim();
      summary.textContent = `${persona.symbol ? `${persona.symbol} ` : ''}${persona.label}: ${character.name} of ${character.home.name}`;
    }
    personaStatus.textContent = reply.ok ? `${persona.label} saved. New tabs carry it.` : `Not saved: ${reply.error}`;
  });
  box.append(summary, form);
  return box;
}
const personaList = (await call('personas')).personas ?? [];
document.getElementById('persona-editors').replaceChildren(...personaList.map(personaEditor));
// The switcher's "Edit identity…" opens #persona-<id>: that persona's editor, open. Its
// editor did not exist yet when the section was first chosen.
function openPersona() {
  const box = document.getElementById(decodeURIComponent(location.hash.slice(1)));
  if (box?.id.startsWith('persona-') && box.tagName === 'DETAILS') {
    showSection();
    box.open = true;
  }
}
openPersona();
window.addEventListener('hashchange', openPersona);

// SponsorBlock: skip, mark or off.
const sponsorStatus = document.getElementById('sponsorblock-status');
const SPONSOR_SAID = { skip: 'Sponsor reads are skipped', mark: 'Segments are marked, not skipped', off: 'SponsorBlock is off' };
for (const input of document.querySelectorAll('input[name=sponsorblock]')) {
  input.checked = input.value === settings.sponsorblock;
  input.addEventListener('change', async () => {
    const reply = await call('setSponsorBlock', { mode: input.value });
    sponsorStatus.textContent = reply.ok ? `${SPONSOR_SAID[input.value]}, from a video page's next load.` : 'Not saved.';
  });
}

// Background tabs (D42): the sites never frozen.
const keepList = document.getElementById('keep-running');
const keepSite = document.getElementById('keep-site');
const keepStatus = document.getElementById('keep-status');

function showKeepRunning(sites) {
  keepList.replaceChildren(...sites.map((site) => {
    const item = document.createElement('li');
    item.append(`${site} `, button('Remove', () => keepRunning(site, false)));
    return item;
  }));
}

async function keepRunning(site, on) {
  const reply = await call('setKeepRunning', { site, on });
  if (!reply.ok) {
    keepStatus.textContent = 'That is not a site: type a name such as example.com.';
    return;
  }
  showKeepRunning(reply.keepRunning);
  keepStatus.textContent = 'Saved. Tabs already frozen wake when you show them.';
  if (on) keepSite.value = '';
}

showKeepRunning(settings.keepRunning);
document.getElementById('keep-add').addEventListener('click', () => keepRunning(keepSite.value, true));
keepSite.addEventListener('keydown', (event) => {
  if (event.key === 'Enter') keepRunning(keepSite.value, true);
});

const lists = document.getElementById('lists');
const shieldStatus = document.getElementById('shield-status');
const update = document.getElementById('update-lists');
// Each list's line under its name: where it comes from and how its copy is.
const states = new Map();

function ago(seconds) {
  const minutes = Math.max(0, Math.round((Date.now() / 1000 - seconds) / 60));
  if (minutes < 2) return 'just now';
  if (minutes < 120) return `${minutes} minutes ago`;
  const hours = Math.round(minutes / 60);
  return hours < 48 ? `${hours} hours ago` : `${Math.round(hours / 24)} days ago`;
}

function describe(list) {
  if (!list.on) return '';
  if (list.updating) return 'updating…';
  if (list.error) return `could not update: ${list.error}`;
  if (list.updated != null) return `updated ${ago(list.updated)}`;
  return 'not downloaded yet';
}

function show(all) {
  for (const list of all) {
    const state = describe(list);
    states.get(list.id).textContent = state ? `${list.from} · ${state}` : list.from;
  }
}

// Asks again every second while a list downloads, for a minute at most.
async function watch() {
  update.disabled = true;
  for (let i = 0; i < 60; i++) {
    const { lists: all } = await call('get');
    show(all);
    if (!all.some((list) => list.updating)) break;
    await new Promise((done) => setTimeout(done, 1000));
  }
  update.disabled = false;
}

// Settings › Languages (D177): the offer, the user's languages, this computer or the AI as the
// translator, the files downloaded, and
// what is never translated. Every change sends the whole of it.
let translateSettings = settings.translate;
const translateStatus = document.getElementById('translate-status');
const languageName = (code) => translateSettings.languages.find((l) => l.code === code)?.name ?? code;
async function setTranslate(change, said) {
  const config = { ...translateSettings.config, ...change };
  const reply = await call('setTranslate', { config });
  if (reply.ok) translateSettings = reply.translate;
  translateStatus.textContent = reply.ok ? said : `Not saved: ${reply.error}.`;
  showTranslate();
}
function showTranslate() {
  const { config, own, languages, ai, downloaded } = translateSettings;
  document.getElementById('translate-device').checked = config.device;
  document.getElementById('translate-downloaded').hidden = !downloaded;
  document.getElementById('translate-downloaded-size').textContent =
    `${Math.max(1, Math.round((downloaded ?? 0) / 1048576))} MB on this computer.`;
  document.getElementById('translate-offer-on').checked = config.offer;
  document.getElementById('own-languages').replaceChildren(
    ...own.map((code, i) => {
      const item = document.createElement('li');
      const named = languages.find((l) => l.code === code);
      item.append(named ? `${named.name} · ${named.native} ` : `${code} `);
      if (i === 0) {
        const first = document.createElement('span');
        first.className = 'small';
        first.textContent = 'pages are translated to this one ';
        item.append(first);
      } else {
        item.append(button('Make first', () => setTranslate(
          { languages: [code, ...own.filter((c) => c !== code)] },
          `Pages are translated to ${languageName(code)}.`,
        )));
      }
      if (own.length > 1) {
        item.append(button('Remove', () => setTranslate(
          { languages: own.filter((c) => c !== code) },
          `${languageName(code)} removed.`,
        )));
      }
      return item;
    }),
  );
  const add = document.getElementById('language-add');
  add.replaceChildren(
    ...languages.filter((l) => !own.includes(l.code)).map((l) => {
      const option = document.createElement('option');
      option.value = l.code;
      option.textContent = `${l.name} · ${l.native}`;
      return option;
    }),
  );
  const aiSwitch = document.getElementById('translate-ai');
  aiSwitch.checked = config.ai;
  aiSwitch.disabled = !ai.may && !config.ai;
  document.getElementById('translate-ai-hint').textContent = ai.may
    ? `Pages you translate are sent to ${ai.to}, as parts of pages.`
    : 'Needs the AI on, on this computer, or a cloud provider you allowed to read parts of pages (Settings › AI).';
  const nevers = [
    ...config.neverLanguages.map((code) => [languageName(code), { neverLanguages: config.neverLanguages.filter((c) => c !== code) }]),
    ...config.neverSites.map((site) => [site, { neverSites: config.neverSites.filter((s) => s !== site) }]),
  ];
  document.getElementById('translate-never').hidden = nevers.length === 0;
  document.getElementById('never-translated').replaceChildren(
    ...nevers.map(([name, change]) => {
      const item = document.createElement('li');
      item.append(`${name} `, button('Offer again', () => setTranslate(change, `${name} is offered again.`)));
      return item;
    }),
  );
}
showTranslate();
document.getElementById('translate-offer-on').addEventListener('change', (event) =>
  setTranslate({ offer: event.target.checked }, `Translation is ${event.target.checked ? 'offered' : 'never offered'}.`));
document.getElementById('translate-device').addEventListener('change', (event) =>
  setTranslate({ device: event.target.checked }, event.target.checked ? 'Pages are translated on this computer.' : 'Pages are no longer translated on this computer.'));
document.getElementById('translate-delete').addEventListener('click', async () => {
  const reply = await call('deleteTranslateModels', {});
  if (reply.ok) translateSettings = reply.translate;
  translateStatus.textContent = reply.ok ? 'The translator\'s files are deleted. They download again when a page needs them.' : 'Not deleted.';
  showTranslate();
});
document.getElementById('translate-ai').addEventListener('change', (event) =>
  setTranslate({ ai: event.target.checked }, event.target.checked ? 'The AI translates pages.' : 'The AI no longer translates pages.'));
document.getElementById('language-add-go').addEventListener('click', () => {
  const code = document.getElementById('language-add').value;
  if (code) setTranslate({ languages: [...translateSettings.own, code] }, `${languageName(code)} added.`);
});

// Settings › Nudges (D152): the master switch and each product.
const nudgesOn = document.getElementById('nudges-on');
const nudgesStatus = document.getElementById('nudges-status');
nudgesOn.checked = settings.nudges.on;
nudgesOn.addEventListener('change', async () => {
  const reply = await call('setNudges', { on: nudgesOn.checked });
  nudgesStatus.textContent = reply.ok ? `Nudges are ${nudgesOn.checked ? 'on' : 'off'}.` : 'Not saved.';
});
for (const product of settings.nudges.products) {
  const label = document.createElement('label');
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.checked = product.on;
  input.addEventListener('change', async () => {
    const reply = await call('setNudge', { id: product.id, on: input.checked });
    nudgesStatus.textContent = reply.ok
      ? `${input.checked ? 'Asks' : 'Never asks'} about ${product.product}.`
      : 'Not saved.';
  });
  const instead = document.createElement('span');
  instead.className = 'small';
  instead.textContent = ` · ${product.alternative} instead`;
  label.append(input, ` ${product.product}`, instead);
  document.getElementById('nudge-products').append(label);
}

for (const list of settings.lists) {
  const label = document.createElement('label');
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.checked = list.on;
  input.addEventListener('change', async () => {
    const reply = await call('setList', { id: list.id, on: input.checked });
    shieldStatus.textContent = reply.ok
      ? `${list.name} is ${input.checked ? 'on' : 'off'}. Shield uses the change in a few seconds.`
      : 'Not saved.';
    if (reply.ok) watch();
  });
  const state = document.createElement('span');
  state.className = 'small list-state';
  states.set(list.id, state);
  label.append(input, ` ${list.name}`, state);
  lists.append(label);
}
show(settings.lists);
update.addEventListener('click', async () => {
  await call('updateLists');
  shieldStatus.textContent = 'Downloading the lists that are on.';
  await watch();
  shieldStatus.textContent = 'Done. Shield uses them in a few seconds.';
});

// Packs: updates on or off, and each pack's version in use.
const packUpdates = document.getElementById('pack-updates');
const packStatus = document.getElementById('pack-status');
if (settings.packs) {
  packUpdates.checked = settings.packs.on;
  const items = settings.packs.packs.map((pack) => {
    const item = document.createElement('li');
    const version = pack.version == null ? `built in (version ${pack.seed})` : `version ${pack.version}`;
    item.textContent = pack.error
      ? `${pack.name}: ${version} (last update: ${pack.error})`
      : `${pack.name}: ${version}`;
    return item;
  });
  document.getElementById('packs').replaceChildren(...items);
  if (!settings.packs.source) packStatus.textContent = 'No packs source yet: the packs built in are used.';
  packUpdates.addEventListener('change', async () => {
    const reply = await call('setPackUpdates', { on: packUpdates.checked });
    packStatus.textContent = reply.ok
      ? `Pack updates are ${packUpdates.checked ? 'on' : 'off'}.`
      : 'Not saved.';
  });
}

// Site fixes: the recipe in use for each site and origin.
const recipesBox = document.getElementById('recipes');
const recipeStatus = document.getElementById('recipe-status');
const recipeJson = document.getElementById('recipe-json');
const ORIGINS = { user: 'yours', pack: 'built in', auto: "Shield's", verifier: "the verifier's", forge: "the AI's" };

const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;

function says(recipe) {
  const parts = [];
  if (recipe.filters) parts.push(plural(recipe.filters, 'rule'));
  if (recipe.steps) parts.push(`${plural(recipe.steps, 'step')} on the page`);
  if (recipe.asked) parts.push(`${plural(recipe.asked, 'place')} loaded at the address as asked`);
  const purpose = recipe.purpose.length ? `, against ${recipe.purpose.join(', ')}` : '';
  const what = parts.length ? parts.join(' and ') : 'nothing to do';
  return `${ORIGINS[recipe.origin] || recipe.origin}, version ${recipe.version} of ${recipe.created}: ${what}${purpose}`;
}

function button(text, action) {
  const element = document.createElement('button');
  element.type = 'button';
  element.textContent = text;
  element.addEventListener('click', action);
  return element;
}

async function changeRecipe(command, body, done) {
  const reply = await call(command, body);
  recipeStatus.textContent = reply.ok ? `${done} Its pages use the change from their next load.` : reply.error || 'Not saved.';
  showRecipes((await call('get')).recipes);
}

function showRecipes(all) {
  recipesBox.replaceChildren();
  document.getElementById('no-recipes').hidden = all.length > 0;
  for (const recipe of all) {
    const id = recipe.id;
    const label = document.createElement('label');
    const on = document.createElement('input');
    on.type = 'checkbox';
    on.checked = recipe.on;
    on.addEventListener('change', () => changeRecipe('setRecipe', { id, on: on.checked }, `The fix for ${recipe.site} is ${on.checked ? 'on' : 'off'}.`));
    const line = document.createElement('span');
    line.className = 'small list-state';
    const checked = recipe.checked ? `. Checked ${new Date(recipe.checked).toLocaleString()}` : '';
    line.textContent = says(recipe) + checked + (recipe.drifted ? ". It stopped working: the site changed. Fix it again from the Shield pane on the site." : '');
    label.append(on, ` ${recipe.site}`, line);
    const json = document.createElement('details');
    const summary = document.createElement('summary');
    summary.textContent = 'Its JSON, to copy or share';
    const text = document.createElement('textarea');
    text.readOnly = true;
    text.rows = 10;
    text.spellcheck = false;
    text.value = recipe.json;
    json.append(summary, text);
    const buttons = document.createElement('p');
    if (recipe.older) {
      const back = () => changeRecipe('rollBackRecipe', { id }, `The fix for ${recipe.site} is back to the version before.`);
      buttons.append(button('Roll back', back), ' ');
    }
    // A built-in fix comes back with the next start: it is switched off instead.
    if (recipe.origin !== 'pack') {
      buttons.append(
        button('Delete', () => {
          if (confirm(`Delete the fix for ${recipe.site}, with its older versions? This cannot be undone.`)) {
            changeRecipe('deleteRecipe', { id }, `The fix for ${recipe.site} is deleted.`);
          }
        }),
      );
    }
    const box = document.createElement('div');
    box.className = 'recipe';
    box.append(label, json, buttons);
    recipesBox.append(box);
  }
}

showRecipes(settings.recipes);
document.getElementById('import-recipe').addEventListener('click', async () => {
  const reply = await call('importRecipe', { json: recipeJson.value });
  if (reply.ok) recipeJson.value = '';
  recipeStatus.textContent = reply.ok ? `Imported as ${reply.id}. Its site uses it from its next load.` : reply.error;
  showRecipes((await call('get')).recipes);
});

// Settings › Sites, the storage manager: every site's storage and cookies, per persona.
const sitesRows = document.getElementById('sites-rows');
const sitesFind = document.getElementById('sites-find');
const sitesClear = document.getElementById('sites-clear');
const sitesStatus = document.getElementById('sites-status');
let sites = [];
let sitesSort = { key: 'bytes', down: true };
const picked = new Set();
const siteKey = (row) => `${row.persona}\n${row.site}`;
const size = (bytes) => {
  if (bytes == null) return '?';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
};
const cell = (text) => {
  const td = document.createElement('td');
  td.textContent = text;
  return td;
};
function showSites() {
  const words = sitesFind.value.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = sites.filter((row) => words.every((w) => `${row.site} ${row.label}`.toLowerCase().includes(w)));
  const { key, down } = sitesSort;
  shown.sort((a, b) => {
    const [x, y] = [a[key] ?? -1, b[key] ?? -1];
    const order = typeof x === 'string' ? x.localeCompare(y) : x - y;
    return down ? -order : order;
  });
  sitesRows.replaceChildren(...shown.map((row) => {
    const tr = document.createElement('tr');
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.checked = picked.has(siteKey(row));
    box.setAttribute('aria-label', `Select ${row.site} in ${row.label}`);
    box.addEventListener('change', () => {
      if (box.checked) picked.add(siteKey(row)); else picked.delete(siteKey(row));
      sitesClear.disabled = picked.size === 0;
    });
    const first = document.createElement('td');
    first.append(box);
    const cookies = row.cookies ? ` + ${row.cookies} cookie${row.cookies === 1 ? '' : 's'}` : '';
    const last = row.last ? new Date(row.last).toLocaleDateString() : '';
    tr.append(first, cell(row.site), cell(row.label), cell(size(row.bytes) + cookies), cell(last));
    return tr;
  }));
  sitesClear.disabled = picked.size === 0;
}
async function readSites() {
  const reply = await call('storageSites');
  sites = reply.rows ?? [];
  const known = new Set(sites.map(siteKey));
  for (const key of [...picked]) if (!known.has(key)) picked.delete(key);
  showSites();
  sitesStatus.textContent = reply.measuring ? 'Measuring…' : `${sites.length} sites keep data.`;
  if (reply.measuring) setTimeout(readSites, 500);
}
async function measureSites() {
  await call('storageScan');
  readSites();
}
document.querySelectorAll('#sites-table th button').forEach((button) => {
  button.addEventListener('click', () => {
    const key = button.dataset.sort;
    sitesSort = { key, down: sitesSort.key === key ? !sitesSort.down : key !== 'site' && key !== 'label' };
    showSites();
  });
});
sitesFind.addEventListener('input', showSites);
document.getElementById('sites-measure').addEventListener('click', measureSites);
sitesClear.addEventListener('click', async () => {
  const items = sites.filter((row) => picked.has(siteKey(row))).map(({ persona, site }) => ({ persona, site }));
  const reply = await call('storageClear', { items });
  picked.clear();
  await readSites();
  sitesStatus.textContent = `Cleared ${reply.cleared} of ${items.length}.`;
});
measureSites();

// Settings › Bookmarks: each one, with a button that deletes it.
const bookmarkList = document.getElementById('bookmark-list');
async function showBookmarks() {
  const { bookmarks } = await call('bookmarks');
  document.getElementById('bookmarks-status').textContent = bookmarks.length ? '' : 'No bookmarks yet.';
  bookmarkList.replaceChildren(...bookmarks.map((mark) => {
    const item = document.createElement('li');
    const link = document.createElement('a');
    link.href = mark.url;
    link.textContent = mark.title || mark.url;
    const folder = document.createElement('span');
    folder.className = 'small';
    folder.textContent = mark.folder ? ` ${mark.folder}` : '';
    const remove = document.createElement('button');
    remove.type = 'button';
    remove.textContent = 'Delete';
    remove.setAttribute('aria-label', `Delete the bookmark ${mark.title || mark.url}`);
    remove.addEventListener('click', async () => {
      await call('deleteBookmark', { id: mark.id });
      showBookmarks();
    });
    item.append(link, folder, ' ', remove);
    return item;
  }));
}
showBookmarks();

// Imports: logins (Vault) and another browser's bookmarks and history (import.js).
await startImports({ onLogins: showVault, onBrowser: showBookmarks });
// Settings › Shortcuts. The app sees a key before this page: while it waits for one, the key
// pressed here is already taken (or not) when the page hears it, and asks for the list again.
let recording = false;
async function showShortcuts(list) {
  const shortcuts = list ?? (await call('shortcuts'));
  recording = shortcuts.some((s) => s.recording);
  const rows = shortcuts.map((s) => {
    const row = document.createElement('tr');
    const name = document.createElement('td');
    name.textContent = s.label;
    const keys = document.createElement('td');
    keys.textContent = s.recording ? 'Press the new key (Esc: keep it as it is)' : s.keys.join(', ');
    const actions = document.createElement('td');
    const change = button('Change', async () => showShortcuts(await call('recordShortcut', { name: s.name })));
    change.setAttribute('aria-label', `Change the key for ${s.label}`);
    actions.append(change);
    if (s.rebound) {
      const reset = button('Reset', async () => showShortcuts(await call('resetShortcut', { name: s.name })));
      reset.setAttribute('aria-label', `Give ${s.label} its own keys back`);
      actions.append(reset);
    }
    row.append(name, keys, actions);
    return row;
  });
  $id('shortcut-list').replaceChildren(...rows);
}
document.addEventListener(
  'keydown',
  (event) => {
    if (!recording) return;
    event.preventDefault();
    showShortcuts();
  },
  true,
);
showShortcuts();

// Settings › Gestures (D174). The app reads strokes from the mouse itself; while it waits for a
// new one, the stroke drawn on this page is taken, and the list is asked for once the button is
// up. Every change sends all of it back.
const arrows = (moves) => [...moves].map((m) => ({ U: '↑', D: '↓', L: '←', R: '→' })[m]).join(' ');
let gestures = null;
async function showGestures(answer) {
  gestures = answer ?? (await call('gestures'));
  const labels = new Map(gestures.actions.map((a) => [a.name, a.label]));
  const options = (selected) => gestures.actions.map((a) => {
    const option = new Option(a.label, a.name);
    option.selected = a.name === selected;
    return option;
  });
  for (const [id, key] of [['on', 'on'], ['trail', 'trail'], ['alt', 'altLeft'], ['rocker', 'rocker'], ['wheel', 'wheel']]) {
    $id(`gestures-${id}`).checked = gestures[key];
  }
  $id('gestures-distance').value = String(gestures.distance);
  const rows = Object.entries(gestures.map).map(([moves, action]) => {
    const row = document.createElement('tr');
    const stroke = document.createElement('td');
    stroke.textContent = arrows(moves);
    const select = document.createElement('select');
    select.append(...options(action));
    select.setAttribute('aria-label', `What ${arrows(moves)} does`);
    select.addEventListener('change', () => saveGestures({ [moves]: select.value }));
    const does = document.createElement('td');
    does.append(select);
    const remove = button('Remove', () => saveGestures({ [moves]: null }));
    remove.setAttribute('aria-label', `Remove the gesture ${arrows(moves)}, ${labels.get(action)}`);
    const actions = document.createElement('td');
    actions.append(remove);
    row.append(stroke, does, actions);
    return row;
  });
  $id('gesture-list').replaceChildren(...rows);
  const pick = $id('gesture-new');
  if (!pick.options.length) pick.append(...options('find'));
  const draw = $id('gesture-draw');
  draw.textContent = gestures.recording ? 'Cancel' : 'Draw';
  draw.disabled = !gestures.on;
  $id('gesture-new-hint').textContent = gestures.recording
    ? `Draw it now with the right button, anywhere on this page, for ${labels.get(gestures.recording)}.`
    : 'Pick what it does, then Draw, and draw it on this page with the right button.';
}
// `change`: moves → an action, or null to remove it. `reset`: the list as it came.
async function saveGestures(change = {}, reset = false) {
  const map = { ...gestures.map, ...change };
  for (const [moves, action] of Object.entries(map)) if (action === null) delete map[moves];
  const body = {
    on: $id('gestures-on').checked,
    trail: $id('gestures-trail').checked,
    altLeft: $id('gestures-alt').checked,
    rocker: $id('gestures-rocker').checked,
    wheel: $id('gestures-wheel').checked,
    distance: Number($id('gestures-distance').value),
    ...(reset ? {} : { map }),
  };
  await showGestures(await call('setGestures', body));
  $id('gestures-status').textContent = reset ? 'The gestures are back as they came.' : '';
}
for (const id of ['on', 'trail', 'alt', 'rocker', 'wheel', 'distance']) {
  $id(`gestures-${id}`).addEventListener('change', () => saveGestures());
}
$id('gestures-reset').addEventListener('click', () => saveGestures({}, true));
$id('gesture-draw').addEventListener('click', async () => {
  const action = gestures.recording ? null : $id('gesture-new').value;
  showGestures(await call('recordGesture', { action }));
});
document.addEventListener('mouseup', (event) => {
  if (event.button === 2 && gestures?.recording) setTimeout(() => showGestures(), 150);
});
document.addEventListener('keydown', async (event) => {
  if (event.key === 'Escape' && gestures?.recording) showGestures(await call('recordGesture', {}));
});
showGestures();
