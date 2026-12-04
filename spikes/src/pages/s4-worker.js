// First statement of the worker script: which injected markers are already here?
const first = { worker: self.__renegade_worker || null, filter: self.__renegade_filter || null };
// Who am I? Dedicated and shared workers are given a name; the service worker has none.
const me = self.registration ? 'service-worker' : self.name;
importScripts('http://127.0.0.1:{{port}}/probe.js?from=' + me);
const answer = async () => {
  // A request made by the worker itself: who gets to see it in the browser process?
  await fetch('http://127.0.0.1:{{port}}/from?from=' + me).catch(() => {});
  return { first, probe: await renegadeProbe() };
};
// Dedicated worker and service worker: answer on the port that came with the message.
self.onmessage = async event => (event.ports[0] || self).postMessage(await answer());
// Shared worker.
self.onconnect = async event => event.ports[0].postMessage(await answer());
