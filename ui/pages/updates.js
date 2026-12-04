// Settings › Updates (M8, docs/specs/updater.md, D132). Only this page's RPC answers:
// rpc/updates, rpc/setUpdateMode, rpc/setUpdateSource, rpc/checkUpdates, rpc/installUpdate, and
// Extensions' rpc/restartRenegade, which restarts through the launcher when there is one.

const $id = (id) => document.getElementById(id);
const call = async (command, body = {}) => {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
};
const modes = document.querySelectorAll('input[name="updates-mode"]');

function show(state) {
  if (state.error) { $id('updates-status').textContent = `Not done: ${state.error}.`; return; }
  $id('updates-version').textContent = state.version;
  let status = state.status;
  if (!status) {
    status = state.installed ? '' : 'Not installed: this copy updates with a new build.';
  }
  $id('updates-status').textContent = status;
  for (const mode of modes) mode.checked = mode.value === state.mode;
  $id('updates-install').hidden = !state.canInstall;
  $id('updates-check').disabled = state.busy || !!state.ready;
  $id('updates-ready').hidden = !state.ready;
  $id('updates-ready-text').textContent = state.ready ? `Renegade ${state.ready} is ready. Your tabs come back.` : '';
  if (document.activeElement !== $id('updates-source')) $id('updates-source').value = state.source;
  if (document.activeElement !== $id('updates-key')) $id('updates-key').value = state.key;
  // Downloads and building run in the background: look again until they are done.
  if (state.busy) setTimeout(async () => show(await call('updates')), 1000);
}

for (const mode of modes) {
  mode.addEventListener('change', async () => show(await call('setUpdateMode', { mode: mode.value })));
}
$id('updates-check').addEventListener('click', async () => show(await call('checkUpdates')));
$id('updates-install').addEventListener('click', async () => show(await call('installUpdate')));
$id('updates-restart').addEventListener('click', () => call('restartRenegade'));
$id('updates-source-go').addEventListener('click', async () => {
  show(await call('setUpdateSource', { source: $id('updates-source').value, key: $id('updates-key').value }));
});
$id('updates-source-reset').addEventListener('click', async () => {
  $id('updates-source').value = '';
  $id('updates-key').value = '';
  show(await call('setUpdateSource', { source: '', key: '' }));
});

show(await call('updates'));
