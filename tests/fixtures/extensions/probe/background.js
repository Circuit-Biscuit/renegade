// Counts the pages the content script saw, in chrome.storage (one count per persona).
chrome.runtime.onMessage.addListener((message, _sender, reply) => {
  if (message !== 'seen') return false;
  chrome.storage.local.get({ seen: 0 }).then(({ seen }) => {
    chrome.storage.local.set({ seen: seen + 1 }).then(() => reply(seen + 1));
  });
  return true;
});
