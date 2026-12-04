// Content script (isolated world, document_start). Leaves its results as attributes on the
// document element, where the page can read them.
(async () => {
  const root = document.documentElement;
  const params = new URLSearchParams(location.search);
  const pane = params.get('as') || 'frame';
  root.dataset.renegadeContent = 'ran at readyState ' + document.readyState;
  if (window !== top) return;

  // Storage, per profile: count visits.
  const { visits = 0 } = await chrome.storage.local.get('visits');
  await chrome.storage.local.set({ visits: visits + 1 });
  root.dataset.renegadeVisits = String(visits + 1);

  // Messaging to the service worker.
  try {
    const reply = await chrome.runtime.sendMessage({ pane, actions: params.has('actions') });
    root.dataset.renegadeReply = JSON.stringify(reply);
  } catch (error) {
    root.dataset.renegadeReply = 'ERROR ' + error.message;
  }
})();
