// Runs in the popup and in the options page: what do the APIs answer from an extension page?
(async () => {
  const from = location.pathname.includes('options') ? 'options' : 'popup';
  const attempt = async (name, fn) => {
    try { return { [name]: await fn() }; } catch (error) { return { [name]: 'ERROR ' + error.message }; }
  };
  const data = Object.assign(
    { url: location.href, apis: typeof chrome.tabs + '/' + typeof chrome.storage },
    await attempt('activeTab', async () =>
      (await chrome.tabs.query({ active: true, currentWindow: true })).map(tab => ({ id: tab.id, url: tab.url }))),
    await attempt('currentTab', async () => { const tab = await chrome.tabs.getCurrent(); return tab ? { id: tab.id, url: tab.url } : null; }),
    await attempt('storage', async () => Object.keys(await chrome.storage.local.get(null))),
    await attempt('badge', () => chrome.action.getBadgeText({})),
    await attempt('sw', () => new Promise(resolve => {
      const port = chrome.runtime.connect();
      port.onMessage.addListener(message => resolve(message));
    })),
  );
  document.getElementById('out').textContent = JSON.stringify(data, null, 1);
  fetch('http://127.0.0.1:47815/report', { method: 'POST', body: JSON.stringify({ from, extensionId: chrome.runtime.id, data }) });
})();
