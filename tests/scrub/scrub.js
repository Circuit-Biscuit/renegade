// Scrub's hand check: stores local storage, an IndexedDB record, a Cache Storage entry, a service
// worker, a cookie for this host and one for the parent domain; reports what is there.

const out = document.getElementById('out');

function idb() {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open('scrub', 1);
    open.onupgradeneeded = () => open.result.createObjectStore('things');
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  });
}

async function store() {
  localStorage.setItem('scrub', 'here');
  const db = await idb();
  await new Promise((resolve) => {
    const tx = db.transaction('things', 'readwrite');
    tx.objectStore('things').put('here', 'scrub');
    tx.oncomplete = resolve;
  });
  const cache = await caches.open('scrub');
  await cache.put('cached', new Response('here'));
  await navigator.serviceWorker.register('sw.js');
  document.cookie = 'host=1; max-age=3600; path=/';
  // Only where the page's host has a parent domain that takes cookies (a.scrub.test: scrub.test).
  const parent = location.hostname.split('.').slice(1).join('.');
  if (parent.includes('.')) document.cookie = `domain=1; max-age=3600; path=/; domain=${parent}`;
  return check();
}

async function check() {
  const db = await idb();
  const record = await new Promise((resolve) => {
    const get = db.transaction('things').objectStore('things').get('scrub');
    get.onsuccess = () => resolve(get.result ?? null);
    get.onerror = () => resolve(null);
  });
  db.close();
  const state = {
    localStorage: localStorage.getItem('scrub'),
    indexedDB: record,
    cacheStorage: (await caches.keys()).length,
    serviceWorkers: (await navigator.serviceWorker.getRegistrations()).length,
    cookies: document.cookie,
  };
  out.textContent = JSON.stringify(state, null, 2);
  return state;
}

window.scrubCheck = { store, check };
document.getElementById('store').addEventListener('click', store);
document.getElementById('check').addEventListener('click', check);
