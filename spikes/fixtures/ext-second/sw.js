// Announces itself to the spike's local server as soon as it runs.
fetch('http://127.0.0.1:47815/report', {
  method: 'POST',
  body: JSON.stringify({ from: 'second-sw', extensionId: chrome.runtime.id, data: 'second extension is running' }),
}).catch(() => {});
