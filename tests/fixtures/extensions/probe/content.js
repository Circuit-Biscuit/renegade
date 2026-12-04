// Marks the page, then the count the service worker keeps.
document.documentElement.dataset.renegadeProbe = 'content';
chrome.runtime.sendMessage('seen').then((seen) => {
  document.documentElement.dataset.renegadeProbe = `seen ${seen}`;
});
