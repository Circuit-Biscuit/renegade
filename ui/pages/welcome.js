// The first run's screens (welcome.html): one shown at a time, Back and Next between them, the
// keyboard on each screen's heading as it shows. The last screen's button opens a new tab.
import { startImports } from './import.js';

const steps = [...document.querySelectorAll('section.step')];
const back = document.getElementById('back');
const next = document.getElementById('next');
const done = document.getElementById('done');
let at = 0;

function show(index, focus = true) {
  at = index;
  steps.forEach((step, i) => {
    step.hidden = i !== at;
  });
  back.hidden = at === 0;
  next.hidden = at === steps.length - 1;
  done.hidden = !next.hidden;
  document.getElementById('skip-all').hidden = !next.hidden;
  document.getElementById('step-count').textContent = `${at + 1} of ${steps.length}`;
  if (focus) steps[at].querySelector('[tabindex="-1"]')?.focus();
}
back.addEventListener('click', () => show(at - 1));
next.addEventListener('click', () => show(at + 1));
show(0, false);

startImports();
