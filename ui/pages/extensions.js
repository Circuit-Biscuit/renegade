// Settings › Extensions (M9, docs/specs/extensions.md). Only this page's RPC answers:
// rpc/extensions, rpc/checkExtension, rpc/installExtension, rpc/setExtension, rpc/removeExtension,
// rpc/setDeveloperMode, rpc/restartRenegade, rpc/addFromStore, rpc/setExtensionUpdates,
// rpc/checkExtensionUpdates, rpc/applyExtensionUpdate, rpc/openExtensionOptions.
// What an extension asks for (`asks`) is put in plain words by the app from its checked manifest,
// never taken from the extension's own text.

const $id = (id) => document.getElementById(id);
const call = async (command, body = {}) => {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
};
const say = (text) => { $id('extensions-status').textContent = text; };
// Set while a store listing's package is on its way: its check is shown once it arrives.
let adding = false;
let checking = false;

function show(state) {
  if (state.error) { say(`Not done: ${state.error}.`); return; }
  $id('extensions-restart').hidden = !state.restart;
  $id('extensions-developer').checked = state.developer;
  $id('extension-folder-row').hidden = !state.developer;
  $id('extensions-updates').checked = state.updates;
  // Downloads run in the background: look again until they are done.
  if (state.busy) setTimeout(async () => show(await call('extensions')), 1000);
  else if (adding) {
    adding = false;
    if (state.store) checked(state.store);
  } else if (checking) {
    checking = false;
    say('Updates checked.');
  }
  const list = $id('extension-list');
  list.replaceChildren();
  for (const ext of state.extensions) {
    const toggle = el('input', { type: 'checkbox', className: 'switch', checked: ext.enabled, title: 'On' });
    toggle.setAttribute('aria-label', `${ext.name} on`);
    toggle.addEventListener('change', async () => show(await call('setExtension', { id: ext.id, enabled: toggle.checked })));
    const remove = el('button', { type: 'button', className: 'ghost danger', textContent: 'Remove' });
    remove.addEventListener('click', async () => show(await call('removeExtension', { id: ext.id })));
    const where = { unpacked: `Unpacked from ${ext.path}`, store: 'From the Chrome Web Store' }[ext.source] ?? 'From a .crx file';
    const name = el('span', { className: 'label', textContent: ext.name, title: ext.id });
    const asks = el('details', { className: 'more' }, el('summary', { textContent: 'What it can do' }),
      el('p', { textContent: access(ext.asks) }));
    const card = el('div', { className: 'card ext' }, icon(ext.name, ext.enabled ? ext.id : null),
      el('div', {}, name, el('span', { className: 'hint', textContent: `${ext.version} · ${where}` }), asks));
    if (ext.options) {
      const options = el('button', { type: 'button', textContent: 'Options' });
      options.addEventListener('click', () => call('openExtensionOptions', { id: ext.id }));
      card.append(options);
    }
    card.append(remove, toggle);
    if (ext.held) card.append(held(ext));
    list.append(card);
  }
}

function el(tag, props = {}, ...children) {
  const element = Object.assign(document.createElement(tag), props);
  element.append(...children);
  return element;
}

// The extension's icon (served for running extensions), else a tile with its first letter.
function icon(name, id) {
  const tile = el('span', { className: 'ext-icon', textContent: [...name.trim()][0]?.toUpperCase() ?? '?' });
  if (!id) return tile;
  const image = el('img', { className: 'ext-icon', src: `extension-icon/${encodeURIComponent(id)}`, alt: '' });
  image.addEventListener('error', () => image.replaceWith(tile));
  return image;
}

// An update that asks for more than the version in use waits for a yes.
function held(ext) {
  const line = document.createElement('p');
  line.className = 'held';
  const update = document.createElement('button');
  update.type = 'button';
  update.textContent = `Update to ${ext.held.version}`;
  update.addEventListener('click', async () => show(await call('applyExtensionUpdate', { id: ext.id })));
  line.append(`Version ${ext.held.version} also asks to: ${ext.held.more.join('; ')}. `, update);
  return line;
}

function access(asks) {
  return asks.length ? `It can: ${asks.join('; ')}.` : 'It asks for nothing that reaches your data.';
}

function checked(reply) {
  if (reply.error) { say(`Not installed: ${reply.error}.`); return; }
  say('');
  $id('extension-check-icon').textContent = icon(reply.name).textContent;
  $id('extension-check-name').textContent = reply.name;
  $id('extension-check-version').textContent = reply.installed
    ? `${reply.version}, replacing ${reply.installed}` : reply.version;
  $id('extension-check-asks').replaceChildren(...(reply.asks.length ? reply.asks : ['Nothing that reaches your data'])
    .map((ask) => el('li', { textContent: ask })));
  $id('extension-check-text').textContent =
    "It runs in every persona. Your personas' disguises are for websites: an extension sees what it can reach as it is.";
  $id('extension-check').showModal();
}

$id('extension-file').addEventListener('change', async (event) => {
  const file = event.target.files[0];
  event.target.value = '';
  if (!file) return;
  // The bytes as base64: the RPC body is JSON.
  const crx = await new Promise((resolve) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(',')[1] ?? '');
    reader.readAsDataURL(file);
  });
  checked(await call('checkExtension', { crx }));
});
$id('extension-folder-go').addEventListener('click', async () => {
  checked(await call('checkExtension', { folder: $id('extension-folder').value }));
});
async function addFromStore(listing) {
  const state = await call('addFromStore', { listing });
  if (state.error) { say(`Not added: ${state.error}.`); return; }
  say('Downloading from the Chrome Web Store…');
  adding = true;
  show(state);
}
$id('extension-store-go').addEventListener('click', () => addFromStore($id('extension-store').value));
// The address bar's Add to Renegade (and the store's own button) opens this page at #add=<id>;
// a downloaded .crx's Open, at #crx=<download id>.
async function addFromAddress() {
  const id = location.hash.match(/^#add=([a-p]{32})$/)?.[1];
  const download = location.hash.match(/^#crx=(\d+)$/)?.[1];
  if (!id && !download) return;
  history.replaceState(null, '', '#extensions');
  $id('extensions').scrollIntoView();
  if (id) await addFromStore(id);
  else checked(await call('checkExtension', { download: Number(download) }));
}
window.addEventListener('hashchange', addFromAddress);
$id('extensions-updates').addEventListener('change', async (event) => {
  show(await call('setExtensionUpdates', { on: event.target.checked }));
});
$id('extensions-updates-go').addEventListener('click', async () => {
  say('Checking for updates…');
  checking = true;
  show(await call('checkExtensionUpdates'));
});
$id('extension-install').addEventListener('click', async () => {
  $id('extension-check').close();
  const state = await call('installExtension');
  show(state);
  if (!state.error) say('Installed.');
});
$id('extension-cancel').addEventListener('click', () => $id('extension-check').close());
$id('extensions-developer').addEventListener('change', async (event) => {
  show(await call('setDeveloperMode', { on: event.target.checked }));
});
$id('extensions-restart-go').addEventListener('click', () => call('restartRenegade'));

show(await call('extensions'));
addFromAddress();
