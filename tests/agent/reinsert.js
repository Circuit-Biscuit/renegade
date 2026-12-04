// For reinsert.html: an ad script that puts its ad back whenever it is gone or hidden, the way
// anti-adblock and refreshing ad code does: a new element every 300 ms.
(function () {
  let n = 0;
  setInterval(function putBack() {
    const ad = document.createElement('div');
    ad.className = 'reinserted-ad';
    ad.textContent = `ad ${n++}`;
    document.getElementById('slot').appendChild(ad);
  }, 300);
})();
