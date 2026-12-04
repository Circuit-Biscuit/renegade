// The address bar's list, and the vault's list of logins under a login field: shows the rows
// the app sends and reports the row clicked. It calls the
// app like the shell does (fetch('rpc/<command>'), renegade://shell/rpc/…) and hears from it
// through renegade.dispatch(event).

const list = document.getElementById('rows');

async function call(command, body = {}) {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
}

function cell(className, text) {
  const node = document.createElement('span');
  node.className = className;
  node.textContent = text;
  return node;
}

function render(rows, selected) {
  list.replaceChildren(
    ...rows.map((row, index) => {
      const item = document.createElement('li');
      item.setAttribute('role', 'option');
      item.dataset.index = index;
      item.className = row.kind;
      item.append(cell('title', row.title || row.url), cell('url', row.url ?? ''));
      // A place used in several personas: one row each, named after the account there.
      if (row.persona) item.append(cell('persona', row.persona));
      // A login of another persona: open the page as that persona instead.
      if (row.open) item.append(cell('switch open', row.open));
      // A command shows its key, when one runs it too.
      if (row.kind === 'command') item.append(row.key ? cell('key', row.key) : cell('hint', 'Command'));
      if (row.kind === 'search') item.append(cell('hint', 'Search'));
      if (row.kind === 'shelf') item.append(cell('hint', 'Shelf'));
      if (row.kind === 'session') item.append(cell('hint', 'Session'));
      if (row.kind === 'bookmark') item.append(cell('hint', 'Bookmark'));
      if (row.kind === 'recall') item.append(cell('hint', 'From your history'));
      return item;
    }),
  );
  select(selected);
}

function select(selected) {
  list.querySelectorAll('li').forEach((item, index) => {
    item.classList.toggle('selected', index === selected);
    item.setAttribute('aria-selected', String(index === selected));
  });
}

// Picked on press: the list goes away before the button comes up.
list.addEventListener('pointerdown', (event) => {
  const item = event.target.closest('li');
  if (!item || event.button !== 0) return;
  event.preventDefault();
  const index = Number(item.dataset.index);
  if (event.target.closest('.never')) call('listNever', { index });
  else if (event.target.closest('.open')) call('listOpen', { index });
  else call('listPick', { index });
});

// A place's row, right-clicked: "Never suggest this site", in the row (this window never takes
// the keyboard, so no menu of its own).
list.addEventListener('contextmenu', (event) => {
  event.preventDefault();
  const item = event.target.closest('li.destination');
  if (!item || item.querySelector('.never')) return;
  item.append(cell('never', 'Never suggest this site'));
});

window.renegade = {
  dispatch(event) {
    if (event.type === 'rows') render(event.rows, event.selected);
    else if (event.type === 'selected') select(event.selected);
  },
};

call('listReady').then((state) => render(state.rows, state.selected));
