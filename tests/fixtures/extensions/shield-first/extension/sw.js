const report = (what, data) => fetch('http://127.0.0.1:47817/report', { method: 'POST', body: JSON.stringify({ from: 'sw', what, data }) }).catch(() => {});
const tryFetch = url => fetch(url, { mode: 'no-cors', cache: 'no-store' }).then(r => 'loaded ' + r.type + ' ' + r.status, e => 'refused ' + e.message);
(async () => {
  report('direct', await tryFetch('https://ad.doubleclick.net/favicon.ico?via=sw'));
  report('dnr-redirect', await tryFetch('http://127.0.0.1:47817/redirect-me?via=sw'));
  report('dnr-redirect-ok', await tryFetch('http://127.0.0.1:47817/redirect-ok?via=sw'));
  report('control', await tryFetch('https://example.org/?via=sw'));
})();
try {
  chrome.webRequest.onBeforeRequest.addListener(d => ({ redirectUrl: 'https://ad.doubleclick.net/favicon.ico?via=webrequest' }), { urls: ['http://127.0.0.1:47817/webrequest-*'] }, ['blocking']);
  report('webRequestBlocking', 'listener added');
} catch (e) { report('webRequestBlocking', 'ERROR ' + e.message); }
try {
  chrome.webRequest.onBeforeRequest.addListener(d => { report('webRequest-seen', d.url); }, { urls: ['https://ad.doubleclick.net/*'] });
  report('webRequest', 'observer added');
} catch (e) { report('webRequest', 'ERROR ' + e.message); }
setTimeout(async () => report('webrequest-redirect', await tryFetch('http://127.0.0.1:47817/webrequest-x')), 3000);
