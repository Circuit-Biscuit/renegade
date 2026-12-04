// The search engine choice, on renegade://settings and renegade://welcome. It talks only to its
// own page's RPC (rpc/get, rpc/setSearchEngine); the app refuses those from any other page.

const call = async (command, body = {}) => {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
};

const list = document.getElementById('engines');
const status = document.getElementById('status');
const { engines, searchEngine, default: defaultId } = await call('get');

for (const engine of engines) {
  const label = document.createElement('label');
  const input = document.createElement('input');
  input.type = 'radio';
  input.name = 'engine';
  input.value = engine.id;
  input.checked = engine.id === searchEngine;
  input.addEventListener('change', async () => {
    const reply = await call('setSearchEngine', { id: engine.id });
    status.textContent = reply.ok ? `Searches now go to ${engine.name}.` : 'Not saved.';
  });
  const note = engine.id === defaultId ? ' (the default)' : '';
  label.append(input, ` ${engine.name}${note}`);
  list.append(label);
}
