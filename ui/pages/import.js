// Bringing your stuff over, on renegade://settings and the first run (renegade://welcome): logins
// from a CSV or Renegade file (rpc/importLogins), and from another browser on this computer
// (rpc/importSources, rpc/importBrowser): its open tabs, bookmarks, history, sign-ins and
// passwords, from one profile or every one (D156). Both pages have the same ids.

const call = async (command, body = {}) => {
  const response = await fetch(`rpc/${command}`, { method: 'POST', body: JSON.stringify(body) });
  return response.json();
};
const $id = (id) => document.getElementById(id);
const KINDS = ['tabs', 'bookmarks', 'history', 'cookies', 'passwords'];
const SAID = {
  tabs: (n) => `${n} open tabs (in saved sessions)`,
  bookmarks: (n) => `${n} bookmarks`,
  history: (n) => `${n} pages of history`,
  cookies: (n) => `${n} sign-ins`,
  passwords: (n) => `${n} passwords`,
};

// `onLogins` and `onBrowser` run after an import, for the page to show what changed.
export async function startImports({ onLogins = () => {}, onBrowser = () => {} } = {}) {
  $id('import-form').addEventListener('submit', async (event) => {
    event.preventDefault();
    const file = $id('import-file').files[0];
    if (!file) return;
    const reply = await call('importLogins', { text: await file.text(), passphrase: $id('import-passphrase').value });
    $id('import-passphrase').value = '';
    $id('logins-import-status').textContent = reply.ok
      ? `${reply.added} logins imported, ${reply.skipped} left out (already in the vault, or no web address).`
      : `Not imported: ${reply.error}.`;
    onLogins();
  });

  const source = $id('import-source');
  const persona = $id('import-persona');
  const status = $id('browser-import-status');
  const { sources, personas } = await call('importSources');
  $id('import').hidden = sources.length === 0;
  const none = $id('import-none');
  if (none) none.hidden = sources.length !== 0;
  source.replaceChildren(...sources.map(({ id, name }) => new Option(name, id)));
  persona.replaceChildren(...personas.map(({ id, label }) => new Option(label, id)));

  const run = async (body) => {
    status.replaceChildren('Importing…');
    $id('import-go').disabled = $id('import-all').disabled = true;
    const reply = await call('importBrowser', { ...body, persona: persona.value });
    $id('import-go').disabled = $id('import-all').disabled = false;
    if (reply.error) {
      status.replaceChildren(`Not imported: ${reply.error}.`);
      return;
    }
    // A paragraph per profile: what came, then what did not and why.
    status.replaceChildren(
      ...reply.results.map((result) => {
        const parts = KINDS.filter((kind) => result[kind] != null).map((kind) => SAID[kind](result[kind]));
        const line = document.createElement('p');
        line.textContent = `${result.name}: ${parts.length ? parts.join(', ') : 'nothing imported'}. ${result.notes.join(' ')}`;
        return line;
      }),
    );
    onLogins();
    onBrowser();
  };
  $id('import-go').addEventListener('click', () => {
    const body = { source: source.value };
    for (const kind of KINDS) body[kind] = $id(`import-${kind}`).checked;
    run(body);
  });
  $id('import-all').addEventListener('click', () => {
    const body = { source: 'all' };
    for (const kind of KINDS) body[kind] = true;
    run(body);
  });
}
