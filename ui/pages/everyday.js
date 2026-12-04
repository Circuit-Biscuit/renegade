// renegade://test/everyday: the buttons say what happened in the line at the top.

const $ = (id) => document.getElementById(id);
const log = (text) => {
  $('log').textContent = text;
};
const on = (id, f) => $(id).addEventListener('click', f);

// A data: picture, which "Save image as" can save: the engine does not save renegade:// files.
fetch('picture.svg')
  .then((response) => response.text())
  .then((svg) => {
    $('picture').src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  });

on('alert', () => {
  alert('Hello from the hand-check page.');
  log('alert closed');
});
on('confirm', () => log(`confirm answered ${confirm('OK or Cancel?')}`));
on('prompt', () => log(`prompt answered ${JSON.stringify(prompt('Type something:', 'renegade'))}`));

function askBeforeLeaving(event) {
  event.preventDefault();
  event.returnValue = '';
}
$('leave').addEventListener('change', (event) => {
  if (event.target.checked) addEventListener('beforeunload', askBeforeLeaving);
  else removeEventListener('beforeunload', askBeforeLeaving);
  log(event.target.checked ? 'leaving now asks first' : 'leaving no longer asks');
});

$('files').addEventListener('change', (event) => {
  const names = [...event.target.files].map((file) => file.name);
  log(names.length ? `chose ${names.length}: ${names.join(', ')}` : 'chose nothing');
});

on('box-fullscreen', () =>
  $('box').requestFullscreen().catch((error) => log(`full screen refused: ${error.message}`)),
);
document.addEventListener('fullscreenchange', () =>
  log(document.fullscreenElement ? 'in full screen' : 'out of full screen'),
);

const media = (kind) => () =>
  navigator.mediaDevices
    .getUserMedia({ [kind]: true })
    .then((stream) => {
      stream.getTracks().forEach((track) => track.stop());
      log(`${kind}: allowed`);
    })
    .catch((error) => log(`${kind}: ${error.name}`));
on('camera', media('video'));
on('microphone', media('audio'));
on('location', () =>
  navigator.geolocation.getCurrentPosition(
    () => log('location: allowed'),
    (error) => log(`location: ${error.message || `error ${error.code}`}`),
  ),
);
on('notifications', () => Notification.requestPermission().then((answer) => log(`notifications: ${answer}`)));
