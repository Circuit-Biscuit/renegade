// Shell UI v0: the tab list, the address bar and the navigation buttons. It calls the app with
// fetch('rpc/<command>') (same origin, renegade://shell/rpc/…) and hears from it through
// renegade.dispatch(event), which the app runs in this page.

const $ = (id) => document.getElementById(id);
const list = $('tabs');
const address = $('address');
const content = $('content');
let tabs = [];
// The toolbar's downloads button: { running, received, total, unknown, newest }, or null.
let downloads = null;
// The personas: { id, label, colour, glyph, character, home, burner }.
let personas = [];
// The shelf, newest first: { id, url, title, trail }.
let shelf = [];
// The windows closed while others stayed open, newest first: { closedAt, tabs, title, url } (D167).
let closedWindows = [];
// The sessions saved, newest first: { id, name, count, summary }.
let sessions = [];
// The spaces, in their order: { id, name, symbol, colour, persona, current, elsewhere } (D171).
let spaces = [];
// Whether the showing page is bookmarked (null: not a tab).
let bookmarked = null;
// The triage sheet ({ proposals: [{ key, text }], undo }), or null.
let triage = null;
let aiWorking = null;
// Trails of more than one tab ({ root, name, size }), and the roots the user folded.
let trails = [];
const folded = new Set();
// The other windows ({ id, title, url }: their showing tab's), for "Move tab to window" (D140).
let windows = [];
// Manual groups ({ id, name, colour, size, folded }, in the tabs' order; D136). The app keeps
// which are folded, with the session (D164).
let groups = [];
const groupFolded = (id) => Boolean(groups.find((g) => g.id === id)?.folded);
// The tabs picked with Ctrl+click and Shift+click, and where a Shift+click range starts.
const selected = new Set();
let anchor = null;
const pinnedList = $('pinned');
// Who each persona is signed in as on the showing page's site: { persona id: account }.
let accounts = {};
// The showing page's site for Shield ({ site, paused, pagePaused }), or null for a page that is
// not a site.
let shield = null;
// What the showing page's site is told about its persona ({ site, character, home, browser,
// cores, gpu, truth, offer }), or null for a page that is not a site.
let identity = null;
// The showing tab's offer to save a login ({ site, username, update }), or null.
let login = null;
// The showing tab's offer to translate its page, or its translation (D177), or null.
let translate = null;
// A link's new tab already open ({ url, title }), or null.
let duplicate = null;
// Split view: the two tabs side by side ([left id, right id]), or null.
let split = null;
// The page peeked at ({ url }), or null.
let peek = null;
// The showing tab's "Sign in as" name, and its look-alike warning ({ site, like }), or null.
let signInAs = null;
let loginWarning = null;
// The extensions' buttons ([{ id, title, popup, icon, pinned }]), none in a burner; and whether
// the puzzle piece shows the unpinned ones too.
let extensions = [];
let allExtensions = false;
// Whether the showing tab is a Chrome Web Store listing (its Add to Renegade button).
let storeListing = false;
// The tab whose address the address bar holds.
let addressTab;

async function call(command, body = {}) {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
}

const active = () => tabs.find((tab) => tab.active);
// The new-tab page shows an empty address bar, ready for typing.
const shown = (url) => (url && !url.startsWith('renegade://newtab') ? url : '');

function letter(tab) {
  try {
    return new URL(tab.url).hostname.replace(/^www\./, '')[0] || '·';
  } catch {
    return '·';
  }
}

function element(tag, className, text) {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function setText(node, text) {
  if (node.textContent !== text) node.textContent = text;
}

// An icon button's name: its tooltip, and what a screen reader says instead of the glyph.
function label(button, text) {
  button.title = text;
  button.setAttribute('aria-label', text);
}

// One line for screen readers (#announce, a polite live region): a download done, the Shield
// count once a page has loaded, the address bar's chosen row, the AI starting.
function announce(text) {
  const region = $('announce');
  // The same words twice are still news: empty first, then say them.
  region.textContent = '';
  requestAnimationFrame(() => {
    region.textContent = text;
  });
}

// One row per tab id, kept for the tab's whole life. Rows are updated in place and never
// rebuilt: a row replaced between mouse down and mouse up loses the click.
const rows = new Map();

function makeRow(id) {
  const row = element('li', '');
  row.dataset.id = id;
  row.addEventListener('pointerdown', (event) => startDrag(event, id, row));
  row.addEventListener('contextmenu', (event) => {
    event.preventDefault();
    // From the menu key the event has no pointer: under the row.
    openTabMenu(id, event.button === 2 ? event.clientY : row.getBoundingClientRect().bottom);
  });
  // A trail's root folds it to one line, and a double-click on that line renames the trail.
  const fold = element('button', 'fold');
  fold.type = 'button';
  fold.hidden = true;
  fold.addEventListener('pointerdown', (event) => event.stopPropagation());
  fold.addEventListener('click', () => {
    if (folded.has(id)) folded.delete(id);
    else folded.add(id);
    renderTabs();
  });
  const select = element('button', 'tab');
  select.type = 'button';
  select.append(element('span', 'who'), element('span', 'icon'), element('span', 'title'));
  // Selected on press, as in other browsers' tab strips. Ctrl+click picks tabs one by one,
  // Shift+click a run of them; the tab menu then acts on all picked.
  select.addEventListener('pointerdown', (event) => {
    if (event.button !== 0) return;
    if (event.ctrlKey || event.shiftKey) {
      pick(id, event.shiftKey);
      return;
    }
    selected.clear();
    anchor = id;
    showSelected();
    call('select', { id });
  });
  // A middle click closes the tab.
  row.addEventListener('auxclick', (event) => {
    if (event.button === 1) call('close', { id });
  });
  select.addEventListener('dblclick', () => {
    if (folded.has(id)) renameTrail(row, id);
  });
  const pin = element('button', 'pin', '📌');
  pin.type = 'button';
  pin.addEventListener('pointerdown', (event) => event.stopPropagation());
  pin.addEventListener('click', () => {
    const tab = tabs.find((t) => t.id === id);
    if (tab) call('pin', { id, pinned: !tab.pinned });
  });
  // A trail's root saves it as a session and closes it.
  const save = element('button', 'save-trail', '⤓');
  save.type = 'button';
  label(save, 'Save and close this trail');
  save.addEventListener('pointerdown', (event) => event.stopPropagation());
  save.addEventListener('click', () => call('saveTrail', { id }));
  const close = element('button', 'close', '×');
  close.type = 'button';
  close.title = 'Close tab (Ctrl+W)';
  close.addEventListener('pointerdown', (event) => event.stopPropagation());
  close.addEventListener('click', () => call('close', { id }));
  // A muted tab's speaker (D164): a click lets its sound out again.
  const muted = element('button', 'muted', '🔇');
  muted.type = 'button';
  muted.hidden = true;
  muted.addEventListener('pointerdown', (event) => event.stopPropagation());
  muted.addEventListener('click', () => call('mute', { id, muted: false }));
  row.append(fold, select, muted, pin, save, close);
  return row;
}

// The folded trail's line becomes a field; Enter keeps the name, Esc or leaving keeps the old.
function renameTrail(row, id) {
  const name = trails.find((t) => t.root === id)?.name ?? '';
  editName(row.querySelector('.title'), name, 'Trail name', (value) => call('renameTrail', { id, name: value }));
}

// `title` becomes a field holding `value`; Enter hands the new value to `save`.
function editName(title, value, what, save) {
  const input = document.createElement('input');
  input.className = 'trail-name';
  input.value = value;
  input.setAttribute('aria-label', what);
  title.replaceChildren(input);
  call('focusShell').then(() => input.select());
  let done = false;
  const finish = (keep) => {
    if (done) return;
    done = true;
    title.textContent = '';
    if (keep) save(input.value);
    else renderTabs();
  };
  input.addEventListener('keydown', (event) => {
    event.stopPropagation();
    if (event.key === 'Enter') finish(true);
    if (event.key === 'Escape') finish(false);
  });
  input.addEventListener('blur', () => finish(false));
}

const personaOf = (tab) => personas.find((p) => p.id === tab?.persona);

function updateRow(row, tab) {
  const [fold, select, muted, pin, save, close] = row.children;
  const trail = trails.find((t) => t.root === tab.id);
  fold.hidden = !trail;
  // A burner's trail is never saved: nothing of a burner reaches the disk.
  save.hidden = !trail || Boolean(personas.find((p) => p.id === tab.persona)?.burner);
  const isFolded = Boolean(trail) && folded.has(tab.id);
  setText(fold, isFolded ? '▸' : '▾');
  fold.classList.toggle('folded', isFolded);
  label(fold, isFolded ? 'Show this trail' : 'Fold this trail');
  row.style.setProperty('--depth', tab.depth);
  row.classList.toggle('stale', tab.stale === true);
  row.classList.toggle('in-split', Boolean(split?.includes(tab.id)));
  row.classList.toggle('selected', selected.has(tab.id));
  row.classList.toggle('grouped', tab.group != null);
  const group = groups.find((g) => g.id === tab.group);
  if (group) row.dataset.colour = group.colour;
  setText(pin, tab.pinned ? '📍' : '📌');
  label(pin, tab.pinned ? `Unpin ${tab.title || 'tab'}` : `Pin ${tab.title || 'tab'}`);
  const persona = personaOf(tab);
  if (persona) row.style.setProperty('--persona', persona.colour);
  const [who, icon, title] = select.children;
  const name = tab.title || shown(tab.url) || 'New tab';
  // The persona's symbol before the icon (D158): a burner's is always ⚡; none set, the stripe
  // alone says whose the tab is. The tab's name says it to a screen reader.
  const symbol = persona?.burner ? '⚡' : persona?.symbol || '';
  setText(who, symbol);
  who.hidden = !symbol;
  who.setAttribute('aria-hidden', 'true');
  const spoken = persona ? `${name}, ${persona.label}` : name;
  if (select.getAttribute('aria-label') !== spoken) select.setAttribute('aria-label', spoken);
  row.classList.toggle('active', tab.active);
  row.classList.toggle('loading', tab.loading);
  if (tab.active) select.setAttribute('aria-current', 'page');
  else select.removeAttribute('aria-current');
  // On the strip the symbol shows only on hover (D164): the tooltip names the persona too.
  const tip = persona ? `${name}\n${symbol ? `${symbol} ` : ''}${persona.label}` : name;
  if (select.title !== tip) select.title = tip;
  muted.hidden = !tab.muted;
  label(muted, `Unmute ${name}`);
  // A renegade:// tab shows Renegade's mark; any other, its site's icon (D159), kept by the app
  // from the last time a page of that host showed it, else the site's first letter.
  const own = (tab.url || '').startsWith('renegade://');
  const favicon = !own && tab.icon ? `url("${tab.icon}")` : '';
  icon.classList.toggle('mark', own);
  icon.classList.toggle('favicon', Boolean(favicon));
  if (icon.style.getPropertyValue('--favicon') !== favicon) icon.style.setProperty('--favicon', favicon);
  setText(icon, own || favicon ? '' : letter(tab));
  // A folded trail is one line: its name and how many tabs it holds.
  if (!title.querySelector('input')) {
    setText(title, isFolded ? `${trail.name} · ${trail.size} tabs` : name);
  }
  close.setAttribute('aria-label', `Close ${name}`);
}

function renderTabs() {
  const ids = new Set(tabs.map((tab) => tab.id));
  for (const [id, row] of rows) {
    if (!ids.has(id)) {
      row.remove();
      rows.delete(id);
    }
  }
  // The showing tab is never folded away; a fold whose trail is gone is forgotten.
  const roots = new Set(trails.map((t) => t.root));
  for (const root of folded) if (!roots.has(root)) folded.delete(root);
  const showing = active();
  if (showing && showing.root !== showing.id) folded.delete(showing.root);
  const groupIds = new Set(groups.map((g) => g.id));
  for (const [id, head] of heads) {
    if (!groupIds.has(id)) {
      head.remove();
      heads.delete(id);
    }
  }
  for (const id of selected) if (!ids.has(id)) selected.delete(id);
  if (typeof menuTab === 'number' && !ids.has(menuTab)) closeTabMenu();
  const placed = { pinned: 0, tabs: 0 };
  const place = (into, key, row) => {
    // Move a row only when it is out of place.
    const at = placed[key]++;
    if (into.children[at] !== row) into.insertBefore(row, into.children[at] ?? null);
  };
  let previous = null;
  tabs.forEach((tab) => {
    let row = rows.get(tab.id);
    if (!row) {
      row = makeRow(tab.id);
      rows.set(tab.id, row);
    }
    updateRow(row, tab);
    // A folded group still shows its showing tab (D164).
    const inFold = groupFolded(tab.group) && !tab.active;
    row.classList.toggle('in-folded-group', inFold);
    row.hidden = (!tab.pinned && tab.root !== tab.id && folded.has(tab.root)) || inFold;
    // A group's line comes before its first tab.
    const group = tab.group !== previous && groups.find((g) => g.id === tab.group);
    if (group) {
      let head = heads.get(group.id);
      if (!head) {
        head = makeHead(group.id);
        heads.set(group.id, head);
      }
      updateHead(head, group, tab.id);
      place(list, 'tabs', head);
    }
    if (!tab.pinned) previous = tab.group;
    if (tab.pinned) place(pinnedList, 'pinned', row);
    else place(list, 'tabs', row);
  });
  // The showing tab is always in view: scrolled to when another tab starts showing.
  if (showing && showing.id !== revealed) {
    revealed = showing.id;
    const row = rows.get(showing.id);
    if (row && !showing.pinned) requestAnimationFrame(() => reveal(row));
  }
  stripScrolled();
}

let revealed = null;

// `row` scrolled into the tab list's view, along the strip or down the sidebar. By hand rather
// than scrollIntoView, which would scroll the page's other boxes too.
function reveal(row) {
  const r = row.getBoundingClientRect();
  const box = list.getBoundingClientRect();
  const margin = 24;
  if (strip) {
    if (r.left < box.left) list.scrollLeft -= box.left - r.left + margin;
    else if (r.right > box.right) list.scrollLeft += r.right - box.right + margin;
  } else if (r.top < box.top) {
    list.scrollTop -= box.top - r.top;
  } else if (r.bottom > box.bottom) {
    list.scrollTop += r.bottom - box.bottom;
  }
}

// The strip past its tabs' minimum width (D159): it scrolls with the wheel and its arrows, which
// show only while some tabs are out of view and go dim at either end.
function stripScrolled() {
  const over = strip && list.scrollWidth > list.clientWidth + 1;
  $('strip-left').hidden = !over;
  $('strip-right').hidden = !over;
  if (!over) return;
  $('strip-left').disabled = list.scrollLeft <= 0;
  $('strip-right').disabled = list.scrollLeft + list.clientWidth >= list.scrollWidth - 1;
}
list.addEventListener('scroll', stripScrolled, { passive: true });
new ResizeObserver(stripScrolled).observe(list);
list.addEventListener('wheel', (event) => {
  if (!strip || event.deltaX !== 0) return;
  event.preventDefault();
  list.scrollLeft += event.deltaY;
}, { passive: false });
for (const [id, way] of [['strip-left', -1], ['strip-right', 1]]) {
  $(id).addEventListener('click', () => {
    list.scrollBy({ left: way * list.clientWidth * 0.7, behavior: 'smooth' });
  });
}

// One line per manual group, kept like the tabs' rows: fold, colour, name. A double-click on
// the name renames the group; a right-click (or the menu key) opens its menu.
const heads = new Map();

function makeHead(id) {
  const head = element('li', 'group-head');
  const fold = element('button', 'fold');
  fold.type = 'button';
  // Shown at once; the app keeps it, and its next state says the same (D164).
  fold.addEventListener('click', () => {
    const group = groups.find((g) => g.id === id);
    if (!group) return;
    group.folded = !group.folded;
    renderTabs();
    call('editGroup', { group: id, folded: group.folded });
  });
  // On the strip the whole chip folds the group; its caret is the button the keyboard reaches.
  head.addEventListener('click', (event) => {
    if (strip && event.target !== fold && !event.target.closest('input')) fold.click();
  });
  const name = element('span', 'title');
  name.addEventListener('dblclick', () => renameGroup(id));
  head.addEventListener('contextmenu', (event) => {
    event.preventDefault();
    openGroupMenu(id, event.button === 2 ? event.clientY : head.getBoundingClientRect().bottom);
  });
  head.append(fold, name);
  return head;
}

function updateHead(head, group, first) {
  const [fold, name] = head.children;
  const isFolded = group.folded;
  head.dataset.colour = group.colour;
  head.dataset.first = first;
  setText(fold, isFolded ? '▸' : '▾');
  fold.classList.toggle('folded', isFolded);
  const called = group.name || 'Group';
  label(fold, isFolded ? `Show ${called}` : `Fold ${called}`);
  fold.setAttribute('aria-expanded', String(!isFolded));
  const count = `${group.size} ${group.size === 1 ? 'tab' : 'tabs'}`;
  if (!name.querySelector('input')) setText(name, isFolded || !group.name ? `${called} · ${count}` : called);
}

function renameGroup(id) {
  const group = groups.find((g) => g.id === id);
  const name = heads.get(id)?.querySelector('.title');
  if (group && name) editName(name, group.name, 'Group name', (value) => call('editGroup', { group: id, name: value }));
}

// A Ctrl+click adds tab `id` to the picked tabs or takes it out (the showing tab is picked
// first); a Shift+click picks the tabs shown from the last one clicked to `id`.
function pick(id, range) {
  const from = anchor ?? active()?.id;
  if (range && from != null) {
    const shownIds = tabs.filter((t) => !rows.get(t.id)?.hidden).map((t) => t.id);
    const [a, b] = [shownIds.indexOf(from), shownIds.indexOf(id)].sort((x, y) => x - y);
    selected.clear();
    if (a >= 0) for (const t of shownIds.slice(a, b + 1)) selected.add(t);
  } else {
    if (!selected.size && active()) selected.add(active().id);
    if (selected.has(id)) selected.delete(id);
    else selected.add(id);
    anchor = id;
  }
  showSelected();
  announce(`${selected.size} ${selected.size === 1 ? 'tab' : 'tabs'} selected`);
}

function showSelected() {
  for (const [id, row] of rows) row.classList.toggle('selected', selected.has(id));
}

// Dragging a tab: within its trail, into another, to the root level, onto the pinned row.
// Pointer events rather than HTML drag and drop: the drop can be anywhere, outside the window too.
let drag = null;

function startDrag(event, id, row) {
  if (event.button !== 0 || event.target.closest('input')) return;
  drag = { id, row, x: event.clientX, y: event.clientY, pointer: event.pointerId, moved: false, drop: null };
}

// Whether tab `id` is `above`, or under it.
function under(id, above) {
  let tab = tabs.find((t) => t.id === id);
  for (let n = 0; tab && n <= tabs.length; n++) {
    if (tab.id === above) return true;
    const parent = tab.parent;
    tab = tabs.find((t) => t.id === parent);
  }
  return false;
}

// Where a drop at (x, y) goes: { node, place, body } (body: the moveTab RPC's), or null.
function dropAt(x, y) {
  const at = document.elementFromPoint(x, y);
  const row = at?.closest('#tabs li, #pinned li');
  const pinned = at?.closest('#pinned');
  // On a group's line: into the group, first.
  if (row?.classList.contains('group-head')) {
    const to = Number(row.dataset.first);
    if (to === drag.id) return null;
    return { node: row, place: 'into', body: { id: drag.id, to, place: 'before' } };
  }
  if (row && !row.hidden) {
    const to = Number(row.dataset.id);
    if (under(to, drag.id)) return null;
    const r = row.getBoundingClientRect();
    // A row of tabs (the pinned row, the strip): before or after it; the tree: under it too.
    let place;
    if (strip || pinned) place = x < r.left + r.width / 2 ? 'before' : 'after';
    else {
      const f = (y - r.top) / r.height;
      place = f < 0.25 ? 'before' : f > 0.75 ? 'after' : 'into';
    }
    return { node: row, place, body: { id: drag.id, to, place } };
  }
  if (pinned) return { node: pinnedList, place: 'end', body: { id: drag.id, end: 'pinned' } };
  if (at?.closest('#tabs')) return { node: list, place: 'end', body: { id: drag.id, end: 'tabs' } };
  return null;
}

function showDrop(drop) {
  const was = drag.drop;
  if (was?.node === drop?.node && was?.place === drop?.place) return;
  was?.node.classList.remove(`drop-${was.place}`);
  drop?.node.classList.add(`drop-${drop.place}`);
  drag.drop = drop;
}

function endDrag(event, dropped) {
  if (!drag) return;
  const { id, row, moved, drop } = drag;
  if (moved) {
    showDrop(null);
    row.classList.remove('dragging');
    document.body.classList.remove('dragging-tab');
    if (dropped && drop) call('moveTab', drop.body);
    const outside = event && (event.clientX < 0 || event.clientY < 0
      || event.clientX >= innerWidth || event.clientY >= innerHeight);
    if (dropped && !drop && outside) droppedOutside(id, event.screenX, event.screenY);
  }
  drag = null;
}

// Tab `id` dropped outside this window, at a point on the screen (DIP): the app moves it into the
// Renegade window there, or a new window there (D143).
function droppedOutside(id, screenX, screenY) {
  call('dropOutside', { id, x: Math.round(screenX), y: Math.round(screenY) });
}

document.addEventListener('pointermove', (event) => {
  if (!drag || event.pointerId !== drag.pointer) return;
  if (!drag.moved) {
    if (Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 5) return;
    drag.moved = true;
    drag.row.setPointerCapture(event.pointerId);
    drag.row.classList.add('dragging');
    document.body.classList.add('dragging-tab');
    closeTabMenu();
  }
  showDrop(dropAt(event.clientX, event.clientY));
});
document.addEventListener('pointerup', (event) => endDrag(event, true));
document.addEventListener('pointercancel', () => endDrag(null, false));
document.addEventListener('keydown', (event) => {
  if (drag?.moved && event.key === 'Escape') endDrag(null, false);
});

// The tab's menu: each move with its key, the trails it can move to, pin, close. ponytail: it
// shows the default keys, not ones rebound in Settings › Shortcuts.
const tabMenu = $('tab-menu');
let menuTab = null;

function menuItem(label, key, action) {
  const item = element('button', '', label);
  item.type = 'button';
  item.setAttribute('role', 'menuitem');
  if (key) item.append(element('kbd', '', key));
  item.addEventListener('click', () => {
    closeTabMenu();
    action();
  });
  return item;
}

function openTabMenu(id, y) {
  const tab = tabs.find((t) => t.id === id);
  if (!tab) return;
  // A tab among several picked: the menu acts on all of them.
  if (selected.has(id) && selected.size > 1) {
    const picked = tabs.filter((t) => selected.has(t.id));
    const items = [];
    if (picked.some((t) => !t.pinned)) items.push(menuItem('Group', '', () => groupTabs(picked)));
    if (picked.some((t) => t.group != null)) items.push(menuItem('Ungroup', '', () => ungroup(picked)));
    // Mute all picked while any still sounds (D164), else unmute them.
    const mute = picked.some((t) => !t.muted);
    items.push(menuItem(mute ? 'Mute tabs' : 'Unmute tabs', '', () => {
      for (const t of picked) call('mute', { id: t.id, muted: mute });
    }));
    items.push(menuItem('Save as session and close', '', () => saveTabs(picked)));
    items.push(menuItem(`Close ${picked.length} tabs`, '', () => {
      for (const t of picked) call('close', { id: t.id });
    }));
    showMenu(id, y, items);
    return;
  }
  const siblings = tabs.filter((t) => t.parent === tab.parent && t.pinned === tab.pinned);
  const at = siblings.indexOf(tab);
  const step = (name) => () => call('stepTab', { id, step: name });
  const items = [];
  if (at > 0) items.push(menuItem('Move up', 'Ctrl+Shift+PgUp', step('up')));
  if (at < siblings.length - 1) items.push(menuItem('Move down', 'Ctrl+Shift+PgDn', step('down')));
  if (at > 0 && !tab.pinned) items.push(menuItem('Under the tab above', 'Alt+Shift+→', step('in')));
  if (tab.parent != null) items.push(menuItem('Out of this trail', 'Alt+Shift+←', step('out')));
  const others = tab.pinned ? [] : trails.filter((t) => t.root !== tab.root);
  if (others.length) {
    items.push(element('div', 'menu-label', 'Move to'));
    for (const t of others) {
      items.push(menuItem(t.name, '', () => call('moveTab', { id, to: t.root, place: 'into' })));
    }
  }
  if (items.length) items.push(element('hr', ''));
  // To another window as it is: no reload (D140).
  items.push(menuItem('Move tab to new window', '', () => call('moveToWindow', { id })));
  if (windows.length) {
    items.push(element('div', 'menu-label', 'Move tab to window'));
    for (const w of windows) {
      const name = w.title || shown(w.url) || 'New tab';
      items.push(menuItem(name, '', () => call('moveToWindow', { id, window: w.id })));
    }
  }
  items.push(element('hr', ''));
  if (!tab.pinned) items.push(menuItem('Group', '', () => groupTabs([tab])));
  if (tab.group != null) items.push(menuItem('Ungroup', '', () => ungroup([tab])));
  items.push(menuItem(tab.pinned ? 'Unpin' : 'Pin', '', () => call('pin', { id, pinned: !tab.pinned })));
  items.push(menuItem(tab.muted ? 'Unmute tab' : 'Mute tab', '', () => call('mute', { id, muted: !tab.muted })));
  items.push(menuItem('Save all tabs as session', '', () => call('saveWindow')));
  items.push(menuItem('Close', 'Ctrl+W', () => call('close', { id })));
  showMenu(id, y, items);
}

// These tabs saved as a session (named after the group, if `group`), and closed.
function saveTabs(picked, group) {
  selected.clear();
  showSelected();
  call('saveTabs', { ids: picked.map((t) => t.id), group });
}

function groupTabs(picked) {
  selected.clear();
  showSelected();
  call('groupTabs', { ids: picked.map((t) => t.id) });
}

// The groups these tabs are in, undone.
function ungroup(picked) {
  for (const group of new Set(picked.map((t) => t.group).filter((g) => g != null))) {
    call('ungroup', { group });
  }
}

// By hue, then the neutrals (D159); the app's tab_groups::COLOURS holds the same names.
const GROUP_COLOURS = ['red', 'coral', 'orange', 'yellow', 'green', 'teal', 'blue', 'indigo', 'purple', 'pink', 'grey', 'light'];

// A group's menu: rename, its colour, ungroup.
function openGroupMenu(id, y) {
  const group = groups.find((g) => g.id === id);
  const head = heads.get(id);
  if (!group || !head) return;
  const swatches = element('div', 'swatches');
  swatches.setAttribute('role', 'group');
  swatches.setAttribute('aria-label', 'Colour');
  for (const colour of GROUP_COLOURS) {
    const swatch = menuItem('', '', () => call('editGroup', { group: id, colour }));
    swatch.dataset.colour = colour;
    swatch.classList.toggle('chosen', colour === group.colour);
    label(swatch, colour[0].toUpperCase() + colour.slice(1));
    swatches.append(swatch);
  }
  // The group's menu closes with its first tab, as a tab's does with the tab.
  showMenu(Number(head.dataset.first), y, [
    menuItem('Rename', '', () => renameGroup(id)),
    swatches,
    element('hr', ''),
    menuItem('Save as session and close', '', () => saveTabs(tabs.filter((t) => t.group === id), id)),
    menuItem('Ungroup', '', () => call('ungroup', { group: id })),
  ]);
}

// The menu for tab `id` (a group's: its first tab's), with these items, beside y.
function showMenu(id, y, items) {
  menuTab = id;
  tabMenu.replaceChildren(...items);
  tabMenu.hidden = false;
  // Beside the row, within the window (with tabs along the top, a pane in the sidebar).
  const room = innerHeight - tabMenu.offsetHeight - 8;
  tabMenu.style.setProperty('--menu-y', `${Math.max(8, Math.min(y, room))}px`);
  call('focusShell').then(() => tabMenu.querySelector('button')?.focus());
}

function closeTabMenu() {
  if (menuTab === null) return;
  menuTab = null;
  tabMenu.hidden = true;
}

tabMenu.addEventListener('keydown', (event) => {
  const items = [...tabMenu.querySelectorAll('button')];
  const at = items.indexOf(document.activeElement);
  if (event.key === 'Escape') closeTabMenu();
  else if (event.key === 'ArrowDown') items[(at + 1) % items.length]?.focus();
  else if (event.key === 'ArrowUp') items[(at + items.length - 1) % items.length]?.focus();
  else return;
  event.preventDefault();
});
document.addEventListener('pointerdown', (event) => {
  if (!tabMenu.contains(event.target)) closeTabMenu();
}, true);
window.addEventListener('blur', closeTabMenu);

// The toolbar's downloads button (D172): shown from this run's first download, a ring of the
// running downloads' progress around its arrow (a turning one while a size is not known). A
// click, or Ctrl+J, opens renegade://downloads.
let lastDownload = null;
function renderDownloads() {
  const button = $('downloads');
  button.hidden = !downloads;
  if (!downloads) return;
  const running = downloads.running > 0;
  button.classList.toggle('running', running);
  button.classList.toggle('busy', running && downloads.unknown);
  const share = running && downloads.total ? Math.min(1, downloads.received / downloads.total) : 0;
  button.style.setProperty('--share', String(share));
  const percent = Math.floor(share * 100);
  const what = running ? `${downloads.running} downloading${downloads.unknown ? '' : `, ${percent} %`}` : 'no download running';
  label(button, `Downloads (Ctrl+J): ${what}`);
  // Said when the newest download ends.
  const newest = downloads.newest;
  if (newest && lastDownload?.id === newest.id && lastDownload.state !== newest.state && ['done', 'failed'].includes(newest.state)) {
    announce(`${newest.name}: ${newest.state === 'done' ? 'downloaded' : 'download failed'}`);
  }
  lastDownload = newest;
}

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;

// The tab whose page is loading: when it is done, the Shield count is said once.
let loadingTab = null;

function renderShield(tab) {
  const button = $('shield');
  button.hidden = !tab || !shield;
  const loaded = tab && !tab.loading && loadingTab === tab.id;
  loadingTab = tab?.loading ? tab.id : loaded ? null : loadingTab;
  if (button.hidden) return;
  const paused = shield.paused || shield.pagePaused;
  const done = tab.blocked + tab.hidden;
  button.classList.toggle('paused', paused);
  setText($('shield-count'), paused || !done ? '' : String(done));
  button.title = paused
    ? `Shield is paused on ${shield.paused ? shield.site : 'this page'}.`
    : `Shield blocked ${plural(tab.blocked, 'request', 'requests')} and hid or changed ${plural(tab.hidden, 'element', 'elements')} on this page.`;
  button.setAttribute('aria-label', button.title);
  if (loaded && !paused && done) announce(button.title);
}

// The account chip: the showing tab's persona. A click opens the switcher (panel.js).
// A burner's name says it is one.
const name = (persona) => (persona.burner ? `⚡ ${persona.label}` : persona.label);

function renderPersonas(tab) {
  const persona = personaOf(tab);
  const chip = $('persona');
  chip.hidden = !persona;
  if (!persona) return;
  chip.style.setProperty('--persona', persona.colour);
  setText($('persona-label'), tab.account || name(persona));
  chip.title = `${tab.account ? `Signed in as ${tab.account}. ` : ''}This tab is ${persona.label}${persona.burner ? ', a burner: it forgets everything when its last tab closes' : ''}. Sites are told you are ${persona.character} of ${persona.home}.`;
  chip.setAttribute('aria-label', chip.title);
  // A site that checks the machine: truth mode is offered on the card, never switched on.
  chip.classList.toggle('offer', !!identity?.offer);
}

// The pane open under its button (D146), and the button that opened the last one: the keyboard
// goes back there when the pane closes, if the keyboard opened it.
let panel = null;
let panelButton = null;
const paneButtons = { shield: 'shield', report: 'shield', persona: 'persona', site: 'site', scrub: 'scrub-more' };
function showExpanded() {
  for (const id of ['shield', 'persona', 'site', 'scrub-more']) {
    $(id).setAttribute('aria-expanded', String(paneButtons[panel] === id));
  }
}

// The shelf's section: its items newest first, those of one trail together under its name.
function renderShelf() {
  $('shelf').hidden = shelf.length === 0;
  setText($('shelf-count'), String(shelf.length));
  const groups = new Map();
  for (const item of shelf) {
    const key = item.trail ? `trail:${item.trail}` : `item:${item.id}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(item);
  }
  const rows = [];
  for (const items of groups.values()) {
    const trail = items[0].trail;
    if (trail) rows.push(element('li', 'trail', trail));
    for (const item of items) {
      const row = element('li', trail ? 'in-trail' : '');
      const restore = element('button', '', item.title || item.url);
      restore.type = 'button';
      restore.title = `${item.url}\nPut it back`;
      restore.addEventListener('click', () => call('unshelve', { id: item.id }));
      row.append(restore);
      rows.push(row);
    }
  }
  $('shelf-list').replaceChildren(...rows);
}

// The closed windows' section: each opens again where it was with a click (D167).
function renderClosedWindows() {
  $('closed-windows').hidden = closedWindows.length === 0;
  setText($('closed-windows-count'), String(closedWindows.length));
  $('closed-windows-list').replaceChildren(
    ...closedWindows.map((w) => {
      const row = element('li', '');
      const count = `${w.tabs} ${w.tabs === 1 ? 'tab' : 'tabs'}`;
      const reopen = element('button', '', `${w.title || w.url} · ${count}`);
      reopen.type = 'button';
      reopen.title = 'Open this window again (Ctrl+Shift+T opens what closed last)';
      reopen.addEventListener('click', () => call('reopenWindow', { closedAt: w.closedAt }));
      row.append(reopen);
      return row;
    }),
  );
}

// Tabs along the top (Settings › Tabs) or down the side: the same rows, moved.
let strip = false;
function placeTabs(along) {
  const side = $('tabs-side');
  const name = along ? 'Tabs on the left' : 'Tabs on top';
  setText(side, name);
  side.title = `${name} (this window; new windows: Settings › Tabs)`;
  if (document.body.classList.contains('strip') === along) return;
  document.body.classList.toggle('strip', along);
  $('strip').hidden = !along;
  if (along) {
    // Pinned tabs first and fixed; the rest scroll between the arrows.
    $('strip').prepend($('spaces'), $('pinned'));
    $('strip-left').after($('tabs'));
    $('all-tabs').after($('new-tab'), $('new-window'), side, $('settings'));
  } else {
    document.querySelector('#sidebar .brand').after($('pinned'), $('tabs'));
    $('sidebar-grip').before($('new-tab'), $('new-window'), side, $('settings'), $('spaces'));
  }
}
$('tabs-side').addEventListener('click', () => call('setWindowStrip', { on: !strip }));

// This window's sidebar width (D165): its edge dragged, or the arrow keys on it; a double-click
// goes back to the default (shell.css's --sidebar). The app clamps it the same way.
const SIDEBAR_MIN = 180;
const SIDEBAR_MAX = 480;
let sidebarWidth = null;
const grip = $('sidebar-grip');
const clampSidebar = (width) => Math.round(Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, width)));
function sizeSidebar(width) {
  const root = document.documentElement.style;
  if (width) root.setProperty('--sidebar', `${width}px`);
  else root.removeProperty('--sidebar');
}
function setSidebarWidth(width) {
  sidebarWidth = width === null ? null : clampSidebar(width);
  sizeSidebar(sidebarWidth);
  call('sidebarWidth', { width: sidebarWidth });
}
grip.addEventListener('pointerdown', (event) => {
  if (event.button !== 0) return;
  event.preventDefault();
  grip.setPointerCapture(event.pointerId);
  grip.classList.add('dragging');
});
grip.addEventListener('pointermove', (event) => {
  if (grip.hasPointerCapture(event.pointerId)) sizeSidebar(clampSidebar(event.clientX));
});
grip.addEventListener('pointerup', (event) => {
  if (!grip.classList.contains('dragging')) return;
  grip.classList.remove('dragging');
  setSidebarWidth(event.clientX);
});
grip.addEventListener('lostpointercapture', () => {
  // Capture lost without a release (the window lost focus): the width the app knows.
  if (!grip.classList.contains('dragging')) return;
  grip.classList.remove('dragging');
  sizeSidebar(sidebarWidth);
});
grip.addEventListener('dblclick', () => setSidebarWidth(null));
grip.addEventListener('keydown', (event) => {
  const step = { ArrowLeft: -16, ArrowRight: 16 }[event.key];
  if (!step) return;
  event.preventDefault();
  setSidebarWidth($('sidebar').getBoundingClientRect().width + step);
});

// The window's buttons (D160) end the first row: the tab strip while it shows, else the top bar.
let maximized = false;
function placeWindowControls() {
  const body = document.body.classList;
  const row = strip && !body.contains('sidebar-hidden') ? $('strip') : $('topbar');
  if ($('window-controls').parentElement !== row) row.append($('window-controls'));
  body.toggle('maximized', maximized);
  const max = $('win-max');
  const label = maximized ? 'Restore' : 'Maximize';
  if (max.title !== label) {
    max.title = label;
    max.setAttribute('aria-label', label);
  }
}

// The vault's offer after a sign-in: a pane that takes no focus and waits for an answer.
function renderLogin() {
  const signIn = $('sign-in-as');
  signIn.hidden = !signInAs;
  if (signInAs) setText(signIn, `Sign in as ${signInAs}`);
  $('login-warning').hidden = !loginWarning;
  if (loginWarning) {
    setText(
      $('login-warning-text'),
      `${loginWarning.site} looks like ${loginWarning.like}, where you have a saved login. ` +
        'Renegade fills nothing here: check the address.',
    );
  }
  $('login-offer').hidden = !login;
  if (!login) return;
  setText($('login-heading'), `${login.update ? 'Update' : 'Save'} login for ${login.site}`);
  setText($('login-who'), login.username || '(no username)');
  setText($('login-save'), login.update ? 'Update password' : 'Save');
}
// The page translator (D177): its top bar button and its pane, which takes no focus.
function renderTranslate() {
  const button = $('translate');
  button.hidden = !translate;
  $('translate-offer').hidden = !translate?.open;
  if (!translate) return;
  const translated = translate.step === 'translated';
  button.classList.toggle('on', translated);
  button.setAttribute('aria-expanded', String(translate.open));
  label(button, translated ? `Translated from ${translate.from}` : 'Translate this page');
  if (!translate.open) return;
  setText($('translate-heading'), translated ? `Translated from ${translate.from}` : 'Translate this page?');
  let what = `This page is in ${translate.from}. Translate it to ${translate.to}?`;
  if (translated) {
    what = translate.busy
      ? `Translating to ${translate.to}: ${translate.done} of ${translate.sent} parts done.`
      : `Shown in ${translate.to}. Text the page adds is translated too.`;
    if (translate.download) {
      const mb = (bytes) => Math.round(bytes / 1048576);
      const [got, total] = translate.download;
      what = `Downloading the translator for ${translate.from}: ${mb(got)} of ${mb(total)} MB.`;
    }
  }
  setText($('translate-what'), translate.error ? `${what} ${translate.error}` : what);
  $('translate-go').hidden = translated;
  $('translate-original').hidden = !translated;
  $('translate-nevers').hidden = translated;
  setText($('translate-dismiss'), translated ? 'Close' : 'Not now');
  setText($('translate-never-language'), `Never translate ${translate.from}`);
  // Where the page's text goes (rule 9).
  setText($('translate-hint'), translate.by ? `Translated by ${translate.by}.` : '');
}
$('translate').addEventListener('click', () => call('translate', { choice: 'open' }));
for (const [id, choice] of [
  ['translate-go', 'translate'], ['translate-original', 'original'], ['translate-dismiss', 'dismiss'],
  ['translate-never-language', 'neverLanguage'], ['translate-never-site', 'neverSite'],
]) {
  $(id).addEventListener('click', () => call('translate', { choice }));
}
$('translate-offer').addEventListener('keydown', (event) => {
  if (event.key === 'Escape') $('translate-dismiss').click();
});

function renderPeek() {
  $('peek-pane').hidden = !peek;
  if (peek) setText($('peek-url'), peek.url);
}
$('peek-keep').addEventListener('click', () => call('peek', { keep: true }));
$('peek-close').addEventListener('click', () => call('peek', { keep: false }));

function renderDuplicate() {
  $('duplicate-offer').hidden = !duplicate;
  if (duplicate) setText($('duplicate-what'), duplicate.title || duplicate.url);
}
for (const [id, choice] of [['duplicate-switch', 'switch'], ['duplicate-open', 'open'], ['duplicate-dismiss', 'dismiss']]) {
  $(id).addEventListener('click', () => call('duplicate', { choice }));
}
$('sign-in-as').addEventListener('click', () => call('signInAs'));
for (const [id, choice] of [['login-save', 'save'], ['login-never', 'never'], ['login-dismiss', 'dismiss']]) {
  $(id).addEventListener('click', () => call('login', { choice }));
}
// Esc on an offer that waits for an answer is its "not now".
for (const [pane, dismiss] of [['duplicate-offer', 'duplicate-dismiss'], ['login-offer', 'login-dismiss']]) {
  $(pane).addEventListener('keydown', (event) => {
    if (event.key === 'Escape') $(dismiss).click();
  });
}

// The showing tab's question for the location: the persona's place first.
function renderLocation(tab) {
  const persona = personaOf(tab);
  $('location-ask').hidden = !tab?.asked || !persona;
  if (!tab?.asked || !persona) return;
  setText($('location-heading'), `${tab.asked} asks where you are`);
  setText($('location-place'), `Send "${persona.home}"`);
  setText($('location-hint'), `Sites are told ${persona.label} lives in ${persona.home}. Your real location tells this site the truth about where you are, and is remembered.`);
}
for (const [id, answer] of [['location-place', 'place'], ['location-real', 'real'], ['location-block', 'block']]) {
  $(id).addEventListener('click', () => call('answerLocation', { answer }));
}

// The sessions' section: each reopens with a click, or goes with its ×.
function renderSessions() {
  $('sessions').hidden = sessions.length === 0;
  setText($('sessions-count'), String(sessions.length));
  $('sessions-list').replaceChildren(
    ...sessions.map((session) => {
      const row = element('li', '');
      const resume = element('button', 'resume', `${session.name} · ${session.count} ${session.count === 1 ? 'tab' : 'tabs'}`);
      resume.type = 'button';
      resume.title = 'Open these tabs again';
      resume.addEventListener('click', () => call('resumeSession', { id: session.id }));
      // With AI, where the user left off: one line the model wrote, shown as text.
      if (session.summary) resume.append(element('span', 'summary', session.summary));
      const asSpace = element('button', 'as-space', '+');
      asSpace.type = 'button';
      label(asSpace, `Open ${session.name} as a new space`);
      asSpace.addEventListener('click', () => call('sessionAsSpace', { id: session.id }));
      const remove = element('button', 'delete', '×');
      remove.type = 'button';
      label(remove, `Delete the session ${session.name}`);
      remove.addEventListener('click', () => call('deleteSession', { id: session.id }));
      row.append(resume, asSpace, remove);
      return row;
    }),
  );
}

// The spaces' row (D171): one round button per space, the window's lit. A click shows it in this
// window (or brings the window that shows it forward); a right-click opens its menu.
function renderSpaces() {
  $('space-list').replaceChildren(
    ...spaces.map((space, i) => {
      const button = element('button', 'space', space.symbol);
      button.type = 'button';
      button.dataset.colour = space.colour;
      button.classList.toggle('current', space.current);
      button.classList.toggle('elsewhere', space.elsewhere);
      button.setAttribute('aria-pressed', String(space.current));
      const where = space.elsewhere ? ' · in another window' : '';
      label(button, `${space.name}${where}${i < 9 ? ` (Alt+${i + 1})` : ''}`);
      button.addEventListener('click', () => call('switchSpace', { id: space.id }));
      button.addEventListener('contextmenu', (event) => {
        event.preventDefault();
        openSpaceMenu(space, i, event.clientY);
      });
      return button;
    }),
  );
}

function openSpaceMenu(space, at, y) {
  const item = (text, action, enabled = true) => {
    const button = menuItem(text, '', action);
    button.disabled = !enabled;
    return button;
  };
  // A space another window shows stays: delete it from there. The last space always stays.
  const deletable = spaces.length > 1 && !space.elsewhere;
  showMenu('space', y, [
    element('div', 'menu-label', `${space.symbol} ${space.name}`),
    item('Edit', () => openSpacePane(space)),
    item(strip ? 'Move left' : 'Move up', () => call('moveSpace', { id: space.id, step: -1 }), at > 0),
    item(strip ? 'Move right' : 'Move down', () => call('moveSpace', { id: space.id, step: 1 }), at < spaces.length - 1),
    element('hr', ''),
    item('Delete (its tabs go to the shelf)', () => call('deleteSpace', { id: space.id }), deletable),
  ]);
}

// The space pane: a new space (`space` null) or one to change. Quick symbols come from the
// persona editor's set (symbols.json); any emoji goes in the field with Win + . (D161).
let editing = null;
let symbolPicks = null;
async function openSpacePane(space) {
  editing = space;
  setText($('space-heading'), space ? `Edit ${space.name}` : 'New space');
  setText($('space-save'), space ? 'Save' : 'Create');
  $('space-name').value = space?.name ?? '';
  $('space-name').placeholder = `Space ${spaces.length + 1}`;
  $('space-symbol').value = space?.symbol ?? '';
  const colour = space?.colour ?? GROUP_COLOURS[spaces.length % GROUP_COLOURS.length];
  $('space-colours').replaceChildren(
    ...GROUP_COLOURS.map((name) => {
      const swatch = element('button', '');
      swatch.type = 'button';
      swatch.dataset.colour = name;
      swatch.setAttribute('role', 'radio');
      swatch.setAttribute('aria-checked', String(name === colour));
      label(swatch, name[0].toUpperCase() + name.slice(1));
      swatch.addEventListener('click', () => {
        for (const other of $('space-colours').children) other.setAttribute('aria-checked', String(other === swatch));
      });
      return swatch;
    }),
  );
  const none = new Option("None: the showing tab's", '');
  const own = personas.filter((p) => !p.burner).map((p) => new Option(p.label, p.id));
  $('space-persona').replaceChildren(none, ...own);
  $('space-persona').value = space?.persona ?? '';
  $('space-pane').hidden = false;
  call('focusShell').then(() => $('space-name').focus());
  if (!symbolPicks) {
    try {
      const sets = await (await fetch('symbols.json')).json();
      symbolPicks = Object.values(sets).flatMap((set) => set.slice(0, 8));
    } catch {
      symbolPicks = [];
    }
  }
  $('space-symbols').replaceChildren(
    ...symbolPicks.map((symbol) => {
      const pick = element('button', '', symbol);
      pick.type = 'button';
      pick.addEventListener('click', () => {
        $('space-symbol').value = symbol;
      });
      return pick;
    }),
  );
}

function closeSpacePane() {
  editing = null;
  $('space-pane').hidden = true;
}

$('space-form').addEventListener('submit', (event) => {
  event.preventDefault();
  const chosen = [...$('space-colours').children].find((s) => s.getAttribute('aria-checked') === 'true');
  const body = {
    name: $('space-name').value,
    symbol: $('space-symbol').value,
    colour: chosen?.dataset.colour ?? '',
    persona: $('space-persona').value || null,
  };
  if (editing) call('editSpace', { id: editing.id, ...body });
  else call('addSpace', body);
  closeSpacePane();
});
$('space-cancel').addEventListener('click', closeSpacePane);
$('space-pane').addEventListener('keydown', (event) => {
  if (event.key === 'Escape') closeSpacePane();
});
$('space-add').addEventListener('click', () => openSpacePane(null));
// The shelf's section opens, in view. With tabs along the top it is in the hidden sidebar, so
// the button shows only down the side.
$('space-shelf').addEventListener('click', () => {
  if ($('shelf').hidden) {
    announce('The shelf is empty.');
    return;
  }
  $('shelf').open = true;
  $('shelf').scrollIntoView({ block: 'nearest' });
});

// All tabs (D159): a pane in the sidebar with a field that finds tabs by title or address. A
// click (or Enter on the first found) shows that tab; Esc closes the pane.
let allTabsOpen = false;
function showAllTabs(open) {
  allTabsOpen = open;
  $('all-tabs-pane').hidden = !open;
  $('all-tabs').setAttribute('aria-expanded', String(open));
  if (!open) return;
  $('all-tabs-find').value = '';
  renderAllTabs();
  call('focusShell').then(() => $('all-tabs-find').focus());
}

function renderAllTabs() {
  if (!allTabsOpen) return;
  const words = $('all-tabs-find').value.toLowerCase().split(/\s+/).filter(Boolean);
  const found = tabs.filter((t) => {
    const text = `${t.title} ${t.url}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
  setText($('all-tabs-count'), words.length ? `${found.length} of ${tabs.length}` : String(tabs.length));
  $('all-tabs-list').replaceChildren(
    ...found.map((tab) => {
      const item = element('li', tab.active ? 'active' : '');
      const go = element('button', 'tab');
      go.type = 'button';
      const icon = element('span', 'icon');
      const own = (tab.url || '').startsWith('renegade://');
      icon.classList.toggle('mark', own);
      if (!own && tab.icon) {
        icon.classList.add('favicon');
        icon.style.setProperty('--favicon', `url("${tab.icon}")`);
      } else if (!own) {
        icon.textContent = letter(tab);
      }
      const name = tab.title || shown(tab.url) || 'New tab';
      go.append(icon, element('span', 'title', name));
      go.title = shown(tab.url) || name;
      if (tab.active) go.setAttribute('aria-current', 'page');
      go.addEventListener('click', () => {
        showAllTabs(false);
        call('select', { id: tab.id });
      });
      item.append(go);
      return item;
    }),
  );
}
$('all-tabs').addEventListener('click', () => showAllTabs(!allTabsOpen));
$('all-tabs-find').addEventListener('input', renderAllTabs);
$('all-tabs-pane').addEventListener('keydown', (event) => {
  const items = [...$('all-tabs-list').querySelectorAll('button')];
  const at = items.indexOf(document.activeElement);
  if (event.key === 'Escape') {
    showAllTabs(false);
    $('all-tabs').focus();
  } else if (event.key === 'Enter' && event.target === $('all-tabs-find')) {
    items[0]?.click();
  } else if (event.key === 'ArrowDown') {
    items[at + 1]?.focus();
  } else if (event.key === 'ArrowUp') {
    (at > 0 ? items[at - 1] : $('all-tabs-find')).focus();
  } else {
    return;
  }
  event.preventDefault();
});

// The triage sheet: each proposal a button; the last one applied can be taken back.
function renderTriage() {
  $('triage').hidden = !triage;
  if (!triage) return;
  $('triage-list').replaceChildren(
    ...triage.proposals.map((proposal) => {
      const row = element('li', '');
      const apply = element('button', '', proposal.text);
      apply.type = 'button';
      apply.addEventListener('click', () => call('triage', { key: proposal.key }));
      row.append(apply);
      return row;
    }),
  );
  if (triage.proposals.length === 0) $('triage-list').append(element('li', 'small', 'Nothing to tidy.'));
  $('triage-undo').hidden = !triage.undo;
  setText($('triage-undo'), triage.undo ? `Undo: ${triage.undo}` : '');
}
$('triage-undo').addEventListener('click', () => call('triageUndo'));
$('triage-close').addEventListener('click', () => call('triageClose'));

// The AI's activity indicator: which feature, and where its data goes (rule 9).
let aiWasWorking = false;
function renderAiWorking() {
  if (aiWorking && !aiWasWorking) announce(`${aiWorking.feature}: sent to ${aiWorking.to}`);
  aiWasWorking = Boolean(aiWorking);
  $('ai-working').hidden = !aiWorking;
  if (!aiWorking) return;
  setText($('ai-working-label'), `AI · ${aiWorking.local ? 'this computer' : aiWorking.to}`);
  $('ai-working').title = `${aiWorking.feature}: sent to ${aiWorking.to}`;
}

function render() {
  renderAiWorking();
  renderTriage();
  renderSessions();
  renderSpaces();
  placeTabs(strip);
  if (!grip.classList.contains('dragging')) sizeSidebar(sidebarWidth);
  placeWindowControls();
  renderTabs();
  if (!strip && allTabsOpen) showAllTabs(false);
  renderAllTabs();
  renderShelf();
  renderClosedWindows();
  renderLogin();
  renderTranslate();
  renderLocation(active());
  renderDuplicate();
  renderPeek();
  renderDownloads();
  const tab = active();
  const zoom = $('zoom');
  zoom.hidden = !tab || tab.zoom === 100;
  if (tab) setText(zoom, `${tab.zoom} %`);
  renderShield(tab);
  renderExtensions();
  // The star: shown on a web page (not in a burner); filled when it is bookmarked.
  const star = $('bookmark');
  const burner = Boolean(personas.find((p) => p.id === tab?.persona)?.burner);
  star.hidden = !shield || burner || bookmarked == null;
  star.classList.toggle('on', Boolean(bookmarked));
  setText(star, bookmarked ? '★' : '☆');
  label(star, bookmarked ? 'Delete the bookmark (Ctrl+D)' : 'Bookmark this page (Ctrl+D)');
  // Scrub and the lock: a site's data and card, on web pages.
  $('scrub').hidden = !shield;
  $('scrub-more').hidden = !shield;
  $('site').hidden = !shield;
  renderPersonas(tab);
  showExpanded();
  $('back').disabled = !tab?.canGoBack;
  $('forward').disabled = !tab?.canGoForward;
  const reload = $('reload');
  setText(reload, tab?.loading ? '✕' : '↻');
  reload.classList.toggle('stop', Boolean(tab?.loading));
  reload.title = tab?.loading ? 'Stop' : 'Reload';
  reload.setAttribute('aria-label', reload.title);
  // Never overwrite what the user is typing, unless another tab now shows: then the text
  // belonged to the old one (a new tab focuses the address bar before its state arrives).
  if (document.activeElement !== address || tab?.id !== addressTab) {
    address.value = shown(tab?.url);
  }
  addressTab = tab?.id;
}

function renderExtensions() {
  $('add-to-renegade').hidden = !storeListing;
  const more = $('extensions-more');
  more.hidden = extensions.length === 0;
  more.setAttribute('aria-expanded', String(allExtensions));
  $('extension-tray').replaceChildren(
    ...extensions.filter((ext) => ext.pinned || allExtensions).map((ext) => {
      const button = element('button', 'extension', ext.icon ? '' : ext.title[0]);
      button.type = 'button';
      button.title = ext.badge ? `${ext.title} (${ext.badge.text})` : ext.title;
      button.setAttribute('aria-label', ext.title);
      button.classList.toggle('pinned', ext.pinned);
      if (ext.icon) {
        const icon = element('img', '', '');
        icon.src = `extension-icon/${ext.id}`;
        icon.alt = '';
        button.append(icon);
      }
      if (ext.badge) {
        const badge = element('span', 'badge', ext.badge.text);
        badge.style.background = ext.badge.color;
        button.append(badge);
      }
      // The popup goes under the button, its right edge at the button's.
      button.addEventListener('click', () => {
        const r = button.getBoundingClientRect();
        call('extensionPopup', { id: ext.id, x: r.left, y: r.top + 2, width: r.width, height: r.height });
      });
      button.addEventListener('contextmenu', (event) => {
        event.preventDefault();
        call('pinExtension', { id: ext.id, pinned: !ext.pinned });
      });
      return button;
    }),
  );
}
$('add-to-renegade').addEventListener('click', () => call('addToRenegade'));
$('extensions-more').addEventListener('click', () => {
  allExtensions = !allExtensions;
  renderExtensions();
});

// The address bar's list (renegade://shell/list.html, in a window of its own over the tab): rows
// for what is typed. The keyboard stays here; the arrow keys choose a row, Enter opens it.
let suggested = 0;
let chosenRow = -1;
// Row one's address was completed in the box (inline completion): Enter opens row one.
let inlineShown = false;
let suggesting = 0;

// The list is a window of its own, never focused: the address bar is the combobox, and the row
// the arrow keys choose is said through #announce.
function listShown(count) {
  suggested = count;
  address.setAttribute('aria-expanded', String(count > 0));
}
function sayRow(row) {
  if (row) announce([row.title || row.url, row.kind === 'destination' ? row.url : row.kind].filter(Boolean).join(', '));
}

function closeList() {
  if (suggested) call('listHide');
  listShown(0);
  chosenRow = -1;
  inlineShown = false;
}

address.addEventListener('input', async (event) => {
  const typed = address.value;
  const asked = ++suggesting;
  const r = address.getBoundingClientRect();
  const anchor = { x: r.left, y: r.bottom + 2, width: r.width };
  const reply = await call('suggest', { text: typed, anchor });
  // Typing went on meanwhile: a later answer is coming.
  if (asked !== suggesting || address.value !== typed) return;
  listShown(reply.rows.length);
  chosenRow = -1;
  inlineShown = false;
  // Completed only while typing forward at the end, never after a deletion.
  const forward = !event.inputType || !event.inputType.startsWith('delete');
  if (reply.inline && forward && address.selectionStart === typed.length) {
    address.value = typed + reply.inline;
    address.setSelectionRange(typed.length, address.value.length);
    inlineShown = true;
  }
});

$('address-form').addEventListener('submit', (event) => {
  event.preventDefault();
  const row = chosenRow >= 0 ? chosenRow : inlineShown ? 0 : null;
  listShown(0);
  chosenRow = -1;
  inlineShown = false;
  call('go', { text: address.value, row });
});
address.addEventListener('focus', () => address.select());
address.addEventListener('blur', closeList);
// The keyboard may still be with the page: ask for it, now that the click has landed here.
address.addEventListener('pointerdown', () => call('focusShell'));
address.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') {
    closeList();
    address.value = shown(active()?.url);
    call('focusPage');
  } else if (event.key === 'Delete' && event.shiftKey && chosenRow >= 0) {
    // Shift+Delete: the chosen place leaves the history; the rows come back without it.
    event.preventDefault();
    call('listRemove', { index: chosenRow }).then((reply) => {
      listShown(reply.rows.length);
      chosenRow = Math.min(chosenRow, suggested - 1);
      call('listSelect', { index: chosenRow >= 0 ? chosenRow : null }).then((r) => sayRow(r.row));
    });
  } else if ((event.key === 'ArrowDown' || event.key === 'ArrowUp') && suggested) {
    event.preventDefault();
    const step = event.key === 'ArrowDown' ? 1 : -1;
    chosenRow = Math.max(-1, Math.min(suggested - 1, chosenRow + step));
    call('listSelect', { index: chosenRow >= 0 ? chosenRow : null }).then((r) => sayRow(r.row));
  }
});
$('back').addEventListener('click', () => call('back'));
$('forward').addEventListener('click', () => call('forward'));
$('reload').addEventListener('click', () => call(active()?.loading ? 'stop' : 'reload'));
$('new-tab').addEventListener('click', () => call('newTab'));
$('new-window').addEventListener('click', () => call('newWindow'));
for (const [id, button] of [['win-min', 'minimize'], ['win-max', 'maximize'], ['win-close', 'close']]) {
  $(id).addEventListener('click', () => call('windowButton', { button }));
}
$('settings').addEventListener('click', () => call('openSettings'));
$('zoom').addEventListener('click', () => call('zoomReset'));
$('downloads').addEventListener('click', () => call('openDownloads'));
// The popups (D146): the four buttons open their pane under them; the app keeps one open at a
// time, and the button again closes it. The pane says it is open (aria-expanded).
function openPanel(pane, button) {
  const r = $(button).getBoundingClientRect();
  const keyboard = document.activeElement === $(button) && $(button).matches(':focus-visible');
  panelButton = button;
  const anchor = { x: r.left, y: r.top, width: r.width, height: r.height };
  call('panel', { pane, anchor, keyboard });
}
for (const [button, pane] of [['shield', 'shield'], ['persona', 'persona'], ['site', 'site'], ['scrub-more', 'scrub']]) {
  $(button).addEventListener('click', () => openPanel(pane, button));
}
$('bookmark').addEventListener('click', () => call('bookmark'));
// One click is the "Dev refresh" preset (or the site's rule); the arrow opens the options.
$('scrub').addEventListener('click', async () => {
  const reply = await call('scrub', { preset: 'button' });
  announce(reply.error ? `Not scrubbed: ${reply.error}.` : 'Scrubbed. The page loads again.');
});

// The tab's window covers #content: tell the app where that is, in CSS pixels (= DIP).
new ResizeObserver(() => {
  const r = content.getBoundingClientRect();
  call('layout', {
    x: Math.round(r.left),
    y: Math.round(r.top),
    width: Math.round(r.width),
    height: Math.round(r.height),
  });
}).observe(content);

// Chromium hides this page while the window cannot be seen (minimized, covered whole, the
// display off): the app then hides the tabs too, so that no page draws unseen.
const reportShown = () => call('shown', { shown: document.visibilityState === 'visible' });
document.addEventListener('visibilitychange', reportShown);
reportShown();

// The on-device translator (D177): a worker, made when the first batch comes; its answers go
// back to the app, which checks them.
let translator = null;
const translating = new Set();

window.renegade = {
  translator(batch) {
    if (!translator) {
      translator = new Worker('translate-worker.js');
      translator.onmessage = ({ data }) => {
        translating.delete(data.id);
        call('translated', data);
      };
      // The worker failed to start: every batch with it fails, and the next starts a new one.
      translator.onerror = (event) => {
        for (const id of translating) call('translated', { id, error: event.message || 'the worker failed' });
        translating.clear();
        translator = null;
      };
    }
    translating.add(batch.id);
    translator.postMessage(batch);
  },
  dispatch(event) {
    if (event.type === 'state') {
      tabs = event.tabs;
      trails = event.trails ?? [];
      windows = event.windows ?? [];
      groups = event.groups ?? [];
      shelf = event.shelf ?? [];
      closedWindows = event.closedWindows ?? [];
      sessions = event.sessions ?? [];
      spaces = event.spaces ?? [];
      triage = event.triage ?? null;
  aiWorking = event.aiWorking ?? null;
      bookmarked = event.bookmarked ?? null;
      strip = event.strip === true;
      sidebarWidth = event.sidebarWidth ?? null;
      document.body.classList.toggle('sidebar-hidden', event.sidebarHidden === true);
      downloads = event.downloads ?? null;
      personas = event.personas;
      accounts = event.accounts;
      shield = event.shield;
      panel = event.panel ?? null;
      identity = event.identity ?? null;
      login = event.login;
      translate = event.translate ?? null;
      duplicate = event.duplicate ?? null;
      split = event.split ?? null;
      peek = event.peek ?? null;
      signInAs = event.signInAs;
      loginWarning = event.loginWarning;
      extensions = event.extensions ?? [];
      storeListing = event.storeListing;
      document.body.classList.toggle('fullscreen', event.fullscreen);
      maximized = event.maximized === true;
      render();
    } else if (event.type === 'listRows') {
      // Search suggestions came, below the rows shown: the arrow keys reach them too.
      if (suggested) listShown(event.count);
    } else if (event.type === 'panelClosed') {
      // Esc or an action closed a pane the keyboard opened: back to its button.
      $(panelButton)?.focus();
    } else if (event.type === 'press') {
      // A shortcut for a button of the shell (Ctrl+Shift+A: the account chip).
      $(event.id)?.click();
    } else if (event.type === 'focusAddress') {
      address.focus();
      address.select();
    } else if (event.type === 'blur') {
      // Keyboard focus went to the page; this page is never told by the engine itself.
      if (document.activeElement === address) {
        address.blur();
        address.value = shown(active()?.url);
      }
    }
  },
};

call('ready').then((state) => {
  tabs = state.tabs;
  trails = state.trails ?? [];
  windows = state.windows ?? [];
  groups = state.groups ?? [];
  shelf = state.shelf ?? [];
  closedWindows = state.closedWindows ?? [];
  sessions = state.sessions ?? [];
  spaces = state.spaces ?? [];
  triage = state.triage ?? null;
  aiWorking = state.aiWorking ?? null;
  bookmarked = state.bookmarked ?? null;
  strip = state.strip === true;
  sidebarWidth = state.sidebarWidth ?? null;
  document.body.classList.toggle('sidebar-hidden', state.sidebarHidden === true);
  downloads = state.downloads ?? null;
  personas = state.personas;
  accounts = state.accounts;
  shield = state.shield;
  panel = state.panel ?? null;
  identity = state.identity ?? null;
  login = state.login;
  translate = state.translate ?? null;
  duplicate = state.duplicate ?? null;
  split = state.split ?? null;
  peek = state.peek ?? null;
  signInAs = state.signInAs;
  loginWarning = state.loginWarning;
  extensions = state.extensions ?? [];
  storeListing = state.storeListing;
  document.body.classList.toggle('fullscreen', state.fullscreen);
  maximized = state.maximized === true;
  render();
  // Started on a new tab: the app gave this page the keyboard, the address bar takes it.
  if (active() && !shown(active().url)) address.focus();
});
