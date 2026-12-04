// The AI's setup (docs/specs/ai.md, First run; D80), on renegade://welcome and in Settings › AI:
// the three roads and the exit. It talks only to its own page's RPC (rpc/ai…); long steps run
// in the app, and this page polls aiState while one does.

const call = async (command, body = {}) => {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
};

const root = document.getElementById('ai');
const welcome = root.dataset.page === 'welcome';
const ROLES = [['think', 'Thinking (fixes, rebuilt pages)'], ['fast', 'Quick jobs (names, checks)'],
  ['embed', 'Search by meaning (tabs, history)'], ['see', 'Looking at pages (optional)']];
const KINDS = [['pageSnapshots', 'Parts of pages (fixes, rebuilt pages, translations, what pages you visit say)'],
  ['screenshots', 'Pictures of pages'], ['tabTitles', 'Open tabs’ titles and addresses'],
  ['history', 'History’s titles and addresses']];
let detecting = false;
let checkedModels = [];
let optOut = 0;

const el = (tag, props = {}, ...children) => {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
};
const button = (text, onClick, className = '') => el('button', { type: 'button', textContent: text, onclick: onClick, className });
// A road is a card (D125): its heading, then its lines and buttons.
const road = (title) => el('section', { className: 'road' }, el('h3', { textContent: title }));
const gb = (mb) => `${(mb / 1024).toFixed(1)} GB`;

async function act(command, body) {
  const reply = await call(command, body);
  if (reply.error) status(reply.error);
  await render();
}

function status(text) {
  document.getElementById('ai-status').textContent = text;
}

function summary(state) {
  const { config } = state;
  switch (config.mode) {
    case 'off': return 'AI is off. Everything else in Renegade works without it.';
    case 'local': return `AI runs on this computer, with ${config.runtime ?? 'a local server'}.`;
    case 'cloud': {
      const name = state.providers.find((p) => p.id === config.provider)?.name ?? config.provider;
      return `AI runs at ${name}, with your key.`;
    }
    default: return 'AI is not set up yet.';
  }
}

function workLine(work) {
  if (!work.busy && !work.error) return [];
  const parts = [el('p', { textContent: work.error ? `It did not work: ${work.error}` : `${work.step}…` })];
  if (work.busy && work.total > 0) {
    parts.push(el('progress', { max: work.total, value: work.done }));
  }
  return parts;
}

function roleSelects(models, roles) {
  const box = el('div');
  for (const [role, label] of ROLES) {
    const select = el('select', { id: `ai-role-${role}` });
    select.append(el('option', { value: '', textContent: '(none)' }));
    for (const model of models) {
      const id = model.id ?? model;
      const fits = model.roles?.includes(role) ? ' (fits)' : '';
      select.append(el('option', { value: id, textContent: `${id}${fits}`, selected: roles[role] === id }));
    }
    select.onchange = () => act('aiRoles', { [role]: select.value });
    box.append(el('p', { className: 'field' }, el('label', { htmlFor: select.id, textContent: label }), select));
  }
  return box;
}

function roadFound(state) {
  const part = road('Use AI software already on this computer');
  part.append(button(detecting ? 'Looking…' : 'Look for it', async () => {
    detecting = true;
    await call('aiDetect');
    render();
  }));
  const found = state.found;
  if (!found) return part;
  detecting = false;
  if (found.running.length === 0) {
    const installed = found.installed.length ? ` ${found.installed.join(', ')} is installed but not running; start it and look again.` : '';
    part.append(el('p', { textContent: `Nothing is running.${installed}` }));
  }
  for (const server of found.running) {
    const n = server.models.length;
    part.append(el('p', {}, `Found ${server.runtime} with ${n} model${n === 1 ? '' : 's'}. `,
      button('Use it', () => act('aiUseLocal', { base: server.base }))));
    if (state.config.mode === 'local' && state.config.base === server.base) {
      part.append(roleSelects(server.models, state.config.roles));
    }
  }
  return part;
}

function roadSetUp(state) {
  const part = road('Set it up for me (recommended)');
  if (state.installerMb == null) {
    part.append(el('p', { textContent: 'Not offered: the models pack names no installer.' }));
    return part;
  }
  const h = state.hardware;
  const speed = h.tier >= 2 ? 'comfortable' : 'slow';
  const models = Object.values(state.pick).filter((m, i, all) => all.indexOf(m) === i).join(', ');
  part.append(el('p', { textContent: `Install Ollama (about ${state.installerMb} MB) and download ${models} (about ${gb(state.modelsMb)}). Runs entirely on this computer. Expected speed on your hardware: ${speed}.` }));
  const needed = state.installerMb + state.modelsMb;
  if (h.freeDiskMb && h.freeDiskMb < needed) {
    part.append(el('p', { textContent: `There is not enough free disk space: ${gb(needed)} needed, ${gb(h.freeDiskMb)} free.` }));
  }
  if (state.config.managed) {
    part.append(el('p', { textContent: 'Installed by Renegade. Removing it deletes the models it downloaded too.' }),
      button('Remove Ollama', () => act('aiUninstall'), 'danger'));
  } else {
    part.append(button('Set it up', () => act('aiSetUp'), 'primary'));
  }
  return part;
}

function roadKey(state) {
  const part = road('Use an API key');
  const provider = el('select', { id: 'ai-provider' });
  for (const p of state.providers) {
    provider.append(el('option', { value: p.id, textContent: p.name, selected: p.id === state.config.provider }));
  }
  const base = el('input', { id: 'ai-base', placeholder: 'https://…/v1', value: state.config.base ?? '' });
  const baseLine = el('p', { className: 'field' }, el('label', { htmlFor: 'ai-base', textContent: 'Address' }), base);
  const key = el('input', { id: 'ai-key', type: 'password', autocomplete: 'off' });
  const cap = el('input', { id: 'ai-cap', type: 'number', min: 0, step: 1, value: state.config.cap == null ? '' : state.config.cap / 1e6 });
  const warning = el('p', { className: 'hint' });
  const update = () => {
    const chosen = state.providers.find((p) => p.id === provider.value);
    baseLine.hidden = !chosen?.needsBase;
    warning.textContent = `With a cloud provider, the parts of pages you ask AI to look at are sent to ${chosen?.name}. Renegade will ask the first time for each kind of data.`;
  };
  provider.onchange = update;
  update();
  part.append(el('p', { className: 'field' }, el('label', { htmlFor: 'ai-provider', textContent: 'Provider' }), provider), baseLine,
    el('p', { className: 'field' }, el('label', { htmlFor: 'ai-key', textContent: 'Key' }), key),
    el('p', { className: 'field' }, el('label', { htmlFor: 'ai-cap', textContent: 'Monthly spending cap' }), cap),
    warning,
    el('p', { className: 'small', textContent: 'The key is kept in Windows’ Credential Manager, never in Renegade’s files or logs.' }),
    button('Save and check the key', async () => {
      const value = key.value;
      key.value = '';
      await call('aiCap', { cap: cap.value === '' ? null : Number(cap.value) });
      await act('aiUseKey', { provider: provider.value, base: base.value, key: value });
    }));
  if (state.config.mode === 'cloud') {
    if (state.work.models.length) checkedModels = state.work.models;
    if (checkedModels.length) part.append(roleSelects(checkedModels, state.config.roles));
    const consents = el('fieldset', { className: 'choice' }, el('legend', { textContent: 'What may be sent' }));
    for (const [kind, label] of KINDS) {
      const box = el('input', { type: 'checkbox', checked: state.config.consents.includes(kind) });
      box.onchange = () => act('aiConsent', { kind, on: box.checked });
      consents.append(el('label', {}, box, label));
    }
    part.append(consents, button('Forget the key', () => act('aiForgetKey'), 'danger'));
  }
  return part;
}

// Upkeep's re-ask without a click (D105): off by default; says what goes where.
function reaskRow(state) {
  const { config } = state;
  const name = config.mode === 'cloud'
    ? (state.providers.find((p) => p.id === config.provider)?.name ?? config.provider)
    : 'the AI on this computer';
  const allowed = config.mode === 'local' || config.consents.includes('pageSnapshots');
  const hint = allowed
    ? `When a site's AI fix stops working, the page's outline goes to ${name} for a new one.`
    : 'Needs “Parts of pages” allowed under What may be sent.';
  const box = el('input', { id: 'ai-reask', type: 'checkbox', className: 'switch', checked: config.reask, disabled: !allowed });
  box.onchange = () => act('aiReask', { on: box.checked });
  return el('div', { className: 'row' },
    el('div', {}, el('label', { className: 'label', htmlFor: 'ai-reask', textContent: 'Fix sites again without asking' }),
      el('span', { className: 'hint', textContent: hint })),
    box);
}

// Upkeep's schedule (D148): off by default, as it loads pages nobody asked for.
function upkeepRow(state) {
  const box = el('input', { id: 'ai-upkeep', type: 'checkbox', className: 'switch', checked: state.config.upkeep });
  box.onchange = () => act('aiUpkeep', { on: box.checked });
  return el('div', { className: 'row' },
    el('div', {}, el('label', { className: 'label', htmlFor: 'ai-upkeep', textContent: "Check site fixes while you're away" }),
      el('span', { className: 'hint', textContent: 'Once a day, idle and on mains power, a recent page of each site with an AI fix loads unseen, as the persona you used there.' })),
    box);
}

// What each job sent, where and when: metadata only, never content (rule 9).
const FEATURES = { forge: 'Site fix', reforge: 'Rebuilt page', 'tab triage': 'Tab triage', 'history search': 'History search' };
const KIND_NAMES = { pageSnapshots: 'Parts of a page', screenshots: 'Screenshot', tabTitles: 'Tab titles', history: 'History' };
const size = (bytes) => (bytes < 1024 ? `${bytes} B` : `${(bytes / 1024).toFixed(1)} KB`);

function sentLog(state) {
  const part = road('What was sent');
  part.append(el('p', { className: 'hint', textContent: `Each job's feature, data, destination and size, never its content. Kept ${state.logDays} days.` }));
  if (state.log.length === 0) {
    part.append(el('p', { className: 'small', textContent: 'Nothing sent yet.' }));
    return part;
  }
  const paid = state.log.some((l) => l.cost > 0);
  const head = ['When', 'Feature', 'Data', 'Sent to', 'Size', ...(paid ? ['Cost'] : [])];
  const table = el('table', {}, el('tr', {}, ...head.map((h) => el('th', { textContent: h }))));
  for (const l of state.log) {
    const cells = [new Date(l.at * 1000).toLocaleString(), FEATURES[l.feature] ?? l.feature,
      KIND_NAMES[l.kind] ?? '—', l.to, size(l.bytes), ...(paid ? [(l.cost / 1e6).toFixed(4)] : [])];
    table.append(el('tr', {}, ...cells.map((c) => el('td', { textContent: c }))));
  }
  part.append(table, button('Clear the log', () => act('aiClearLog')));
  return part;
}

// The exit on the welcome page: three confirmations, then never asked again (the spec's flow).
function exit() {
  const part = el('section', { className: 'exit' });
  const steps = [
    ['Browse without AI?', 'Without it there are no site-specific ad fixes, rebuilt pages, automatic upkeep, tab triage or smart history search.', 'Set it up (recommended)', 'Continue without'],
    ['It runs on your computer.', 'Local means private and free: nothing leaves this computer, and it can be removed in one click.', 'OK, set it up', 'Still no'],
    ['Last check.', 'Everything else in Renegade works without AI, and AI can be switched on later from Settings.', 'Set it up', 'Turn AI off'],
  ];
  if (optOut === 0) {
    part.append(button('No AI', () => { optOut = 1; render(); }, 'ghost'));
    return part;
  }
  const [title, text, yes, no] = steps[optOut - 1];
  part.append(el('h3', { textContent: title }), el('p', { className: 'hint', textContent: text }),
    button(yes, () => { optOut = 0; render(); document.getElementById('ai').scrollIntoView(); }, 'primary'),
    ' ',
    button(no, async () => {
      if (optOut === 3) {
        optOut = 0;
        await act('aiOff');
      } else {
        optOut += 1;
        render();
      }
    }));
  return part;
}

let polling = null;

async function render() {
  const state = await call('aiState');
  const parts = [el('p', { className: 'ai-summary', textContent: summary(state) }), ...workLine(state.work)];
  if (welcome && state.config.mode === 'off') {
    // The choice is respected: no more questions here.
    root.replaceChildren(...parts);
    return;
  }
  parts.push(roadFound(state), roadSetUp(state), roadKey(state));
  if (welcome && state.config.mode === 'undecided') parts.push(exit());
  if (!welcome && (state.config.mode === 'local' || state.config.mode === 'cloud')) parts.push(reaskRow(state), upkeepRow(state));
  if (!welcome) parts.push(sentLog(state));
  if (!welcome && state.config.mode !== 'off') parts.push(button('Turn AI off', () => act('aiOff'), 'ghost'));
  parts.push(el('p', { id: 'ai-status', className: 'small', role: 'status' }));
  root.replaceChildren(...parts);
  const waiting = state.work.busy || (detecting && !state.found);
  if (waiting && !polling) polling = setInterval(render, 1000);
  if (!waiting && polling) {
    clearInterval(polling);
    polling = null;
  }
}

render();
