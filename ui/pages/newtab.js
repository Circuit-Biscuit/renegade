// renegade://newtab/, the new tab and home page (newtab.html, D157). Its data comes from
// rpc/get, again each time the tab shows; its buttons ask the app (rpc/go, rpc/newTab,
// rpc/unshelve, rpc/reopenWindow, rpc/resumeSession, rpc/deleteSession). Titles are text; only web addresses become links.

const call = async (command, body = {}) => {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
};
const $ = (id) => document.getElementById(id);
const number = new Intl.NumberFormat();
const web = (url) => /^https?:\/\//i.test(url);
const host = (url) => {
  try {
    return new URL(url).host.replace(/^www\./, '');
  } catch {
    return url;
  }
};

const tabs = (n) => `${number.format(n)} ${n === 1 ? 'tab' : 'tabs'}`;

function span(className, text) {
  const element = document.createElement('span');
  element.className = className;
  element.textContent = text;
  return element;
}

// A page: its title over its site, a link when it is a web address.
function page({ url, title }) {
  const element = document.createElement(web(url) ? 'a' : 'span');
  if (web(url)) element.href = url;
  element.append(span('title', title || host(url)), span('host', host(url)));
  return element;
}

function button(label, onClick, ...content) {
  const element = document.createElement('button');
  element.type = 'button';
  element.className = 'ghost';
  element.setAttribute('aria-label', label);
  element.append(...content);
  element.addEventListener('click', async () => {
    await call(...onClick());
    show();
  });
  return element;
}

const fill = (id, rows, make) => {
  $(id).replaceChildren(
    ...rows.map((row) => {
      const item = document.createElement('li');
      item.append(make(row));
      return item;
    }),
  );
};

async function show() {
  const data = await call('get');
  $('shield-today').textContent = number.format(data.shield.today);
  $('shield-total').textContent = number.format(data.shield.total);

  // Each persona's symbol (D158), or its colour dot when it has none.
  const personas = data.personas.map((p) => {
    const dot = span(p.symbol ? 'symbol' : 'dot', p.symbol);
    if (!p.symbol) dot.style.background = p.colour;
    return { ...p, dot };
  });
  fill('personas', personas, (p) =>
    button(`New tab as ${p.label}`, () => ['newTab', { persona: p.id }], p.dot, span('title', p.label)),
  );
  const burner = document.createElement('li');
  burner.append(button('New burner tab: forgets everything when closed', () => ['newTab', { burner: true }], span('dot burner', ''), span('title', 'Burner')));
  $('personas').append(burner);

  fill('recent', data.recent, page);
  fill('frequent', data.frequent, page);
  // Closed windows first (D167), then closed tabs, each newest first.
  const windows = (data.closedWindows ?? []).map((w) => ({ ...w, window: true }));
  fill('shelf', [...windows, ...data.shelf], (s) =>
    s.window
      ? button(`Reopen the window with ${s.title || host(s.url)}`, () => ['reopenWindow', { closedAt: s.closedAt }], span('title', `Window · ${tabs(s.tabs)}`), span('host', s.title || host(s.url)))
      : button(`Reopen ${s.title || host(s.url)}`, () => ['unshelve', { id: s.id }], span('title', s.title || host(s.url)), span('host', host(s.url))),
  );
  fill('sessions', data.sessions, (s) => {
    const open = button(`Open the session ${s.name}`, () => ['resumeSession', { id: s.id }], span('title', s.name), span('host', s.summary || tabs(s.count)));
    const remove = button(`Delete the session ${s.name}`, () => ['deleteSession', { id: s.id }], '×');
    remove.classList.add('remove');
    remove.title = 'Delete this session';
    const both = document.createDocumentFragment();
    both.append(open, remove);
    return both;
  });

  $('import-lead').hidden = !data.littleHistory;
  $('import-link').hidden = data.littleHistory;
}

$('go').addEventListener('submit', (event) => {
  event.preventDefault();
  const text = $('go-text').value.trim();
  if (text) call('go', { text });
});
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') show();
});
show();
