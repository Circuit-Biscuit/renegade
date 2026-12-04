// renegade://downloads/ (D172): the list from rpc/list, grouped by day and found by name or
// site. Asked again every second while something downloads (progress), every three while the
// page shows; missing files are checked whenever the page shows again ("Deleted").

const $ = (id) => document.getElementById(id);
let downloads = [];
let timer = null;

async function call(command, body = {}) {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
}

function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function announce(text) {
  setText($('announce'), text);
}

function size(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  if (bytes < 1024 ** 3) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
}

function duration(seconds) {
  if (seconds < 60) return `${Math.max(1, Math.round(seconds))} s`;
  if (seconds < 3600) return `${Math.round(seconds / 60)} min`;
  return `${Math.floor(seconds / 3600)} h ${Math.round((seconds % 3600) / 60)} min`;
}

// What the row says under the name.
function status(d) {
  switch (d.state) {
    case 'inProgress': {
      const of = d.total ? ` of ${size(d.total)}` : '';
      if (!d.speed) return `${size(d.received)}${of}`;
      const left = d.total > d.received ? `, ${duration((d.total - d.received) / d.speed)} left` : '';
      return `${size(d.received)}${of} · ${size(d.speed)}/s${left}`;
    }
    case 'paused': return `Paused · ${size(d.received)}${d.total ? ` of ${size(d.total)}` : ''}`;
    case 'done': return size(d.size);
    case 'deleted': return 'Deleted';
    case 'cancelled': return 'Cancelled';
    default: return 'Failed';
  }
}

// The file's type, as a short badge: its extension, else its MIME type's kind.
function kind(d) {
  const dot = d.name.lastIndexOf('.');
  const ext = dot > 0 ? d.name.slice(dot + 1) : '';
  if (ext && ext.length <= 5) return ext.toUpperCase();
  return (d.mime.split('/')[0] || 'file').slice(0, 5).toUpperCase();
}

// The actions each state offers: [action, label].
const ACTIONS = {
  inProgress: [['pause', 'Pause'], ['cancel', 'Cancel']],
  paused: [['resume', 'Resume'], ['cancel', 'Cancel']],
  done: [['open', 'Open'], ['show', 'Show in folder']],
  deleted: [],
  failed: [['retry', 'Retry']],
  cancelled: [['retry', 'Retry']],
};

async function act(d, action) {
  const reply = await call('act', { id: d.id, action });
  if (reply.error) announce(`${d.name}: ${reply.error}`);
  else if (action === 'remove') announce(`${d.name} removed from the list. The file is kept.`);
  refresh();
}

async function copyLink(d) {
  try {
    await navigator.clipboard.writeText(d.url);
  } catch {
    // The clipboard API may be refused here: the old way.
    const field = element('textarea');
    field.value = d.url;
    document.body.append(field);
    field.select();
    document.execCommand('copy');
    field.remove();
  }
  announce('Link copied.');
}

// One row per download, kept and updated in place so focus stays on its buttons.
const rows = new Map();

function makeRow(d) {
  const row = element('li', 'download');
  const badge = element('span', 'kind');
  const body = element('div', 'body');
  const name = element('span', 'name');
  const meta = element('span', 'meta');
  const progress = element('progress');
  progress.max = 1;
  const actions = element('div', 'actions');
  body.append(name, meta, progress);
  row.append(badge, body, actions);
  row.parts = { badge, name, meta, progress, actions };
  // Open on a double-click of a finished file.
  row.addEventListener('dblclick', (event) => {
    if (row.download.state === 'done' && !event.target.closest('button')) act(row.download, 'open');
  });
  return row;
}

function updateRow(row, d) {
  const before = row.download?.state;
  row.download = d;
  const { badge, name, meta, progress, actions } = row.parts;
  row.className = `download ${d.state}`;
  setText(badge, kind(d));
  setText(name, d.name);
  name.title = d.name;
  const where = [d.site, d.burner ? 'burner' : ''].filter(Boolean).join(' · ');
  setText(meta, [status(d), where].filter(Boolean).join(' — '));
  const running = d.state === 'inProgress' || d.state === 'paused';
  progress.hidden = !running;
  if (running) {
    if (d.total) progress.value = d.received / d.total;
    else progress.removeAttribute('value');
  }
  if (before === d.state) return;
  if (before && (d.state === 'done' || d.state === 'failed')) announce(`${d.name}: ${status(d)}`);
  const buttons = ACTIONS[d.state].map(([action, label]) => {
    const button = element('button', 'ghost', label);
    button.type = 'button';
    button.addEventListener('click', () => act(row.download, action));
    return button;
  });
  const copy = element('button', 'ghost', 'Copy link');
  copy.type = 'button';
  copy.addEventListener('click', () => copyLink(row.download));
  buttons.push(copy);
  if (!running) {
    const remove = element('button', 'ghost remove', '×');
    remove.type = 'button';
    remove.title = 'Remove from list (keeps the file)';
    remove.setAttribute('aria-label', `Remove ${d.name} from the list`);
    remove.addEventListener('click', () => act(row.download, 'remove'));
    buttons.push(remove);
  }
  actions.replaceChildren(...buttons);
}

// "Today", "Yesterday", else the date.
function dayOf(ms) {
  const day = new Date(ms);
  day.setHours(0, 0, 0, 0);
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const days = Math.round((today - day) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return day.toLocaleDateString(undefined, { weekday: 'long', day: 'numeric', month: 'long', year: day.getFullYear() === today.getFullYear() ? undefined : 'numeric' });
}

function render() {
  const query = $('find').value.trim().toLowerCase();
  const shown = downloads.filter((d) => !query || d.name.toLowerCase().includes(query) || d.site.toLowerCase().includes(query));
  const ids = new Set(downloads.map((d) => d.id));
  for (const id of rows.keys()) if (!ids.has(id)) rows.delete(id);
  const groups = [];
  for (const d of shown) {
    const day = dayOf(d.startedAt);
    if (groups.at(-1)?.day !== day) groups.push({ day, items: [] });
    let row = rows.get(d.id);
    if (!row) {
      row = makeRow(d);
      rows.set(d.id, row);
    }
    updateRow(row, d);
    groups.at(-1).items.push(row);
  }
  // Rebuilt only when the rows or their order changed: progress alone leaves the list alone.
  const key = groups.map((g) => `${g.day}:${g.items.map((r) => r.download.id).join(',')}`).join('|');
  if ($('days').dataset.key !== key) {
    $('days').dataset.key = key;
    $('days').replaceChildren(...groups.map((g) => {
      const section = element('section', 'day');
      const list = element('ol', 'list');
      list.append(...g.items);
      section.append(element('h2', '', g.day), list);
      return section;
    }));
  }
  $('empty').hidden = shown.length > 0;
  setText($('empty'), query ? 'No download matches.' : 'Nothing downloaded in the last 90 days.');
}

async function refresh(check = false) {
  const reply = await call('list', { check });
  downloads = reply.downloads ?? [];
  render();
  clearTimeout(timer);
  const running = downloads.some((d) => d.state === 'inProgress' || d.state === 'paused');
  // ponytail: polled, as Settings polls its lists; a push from the app if this ever costs.
  if (document.visibilityState === 'visible') timer = setTimeout(refresh, running ? 1000 : 3000);
}

$('find').addEventListener('input', render);

// Clear…: a small menu of ages.
const clear = $('clear');
const menu = $('clear-menu');
function showMenu(open) {
  menu.hidden = !open;
  clear.setAttribute('aria-expanded', String(open));
  if (open) menu.querySelector('button').focus();
}
clear.addEventListener('click', () => showMenu(menu.hidden));
menu.addEventListener('click', async (event) => {
  const item = event.target.closest('button');
  if (!item) return;
  showMenu(false);
  const days = item.dataset.days ? Number(item.dataset.days) : undefined;
  await call('clear', days ? { days } : {});
  announce(days ? `Downloads older than ${item.textContent.replace('Older than ', '')} cleared.` : 'Downloads list cleared.');
  refresh();
});
document.addEventListener('click', (event) => {
  if (!menu.hidden && !event.target.closest('#clear, #clear-menu')) showMenu(false);
});
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !menu.hidden) {
    showMenu(false);
    clear.focus();
  }
});

document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') refresh(true);
});
refresh(true);
$('find').focus();
