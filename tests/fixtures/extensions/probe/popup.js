chrome.storage.local.get({ seen: 0 }).then(({ seen }) => {
  document.getElementById('seen').textContent = seen;
});
