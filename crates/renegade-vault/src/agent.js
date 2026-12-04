// The vault's part of the page agent (docs/specs/site-data-and-vault.md, "Saving"). The engine
// runs it in every http and https frame of a tab, in the page's own world, before the page's
// scripts, beside Shield's agent. It is an expression: a function the app calls with `send`,
// which passes a JSON message to the app.
//
// It tells the app three things:
// - `vault.submit`: a form with a filled-in password field was sent (a submit, or a click or
//   Enter where there is no form): the username and the password. On a sign-up or change form,
//   the password is the last password field's: the new one.
// - `vault.settled`: whether a password field still shows, once the frame's page has loaded
//   (the top frame only) and, after a submit, as soon as the frame's password fields are gone
//   (a sign-in that does not load a new page). The app offers to save only after a sign-in that
//   worked: a new page, or a page, without a password field.
// - `vault.focus` and `vault.blur`: a login field of the top frame took or lost the keyboard,
//   with where it is in the viewport (CSS pixels), for the list of logins under it, and whether
//   its form asks for a new password (a sign-up or change form: a field marked
//   `new-password`, or two password fields or more), where the list offers a strong one. A
//   contact or address field (a name, e-mail, phone or address, by its `autocomplete` or its
//   name) is told too, with `contact`, for the saved details: `contact.js` decides what goes
//   where, this only spots the field.
//   Filling is not done here: the app runs `fill.js` in the top frame when the user picks.
//
// The page's scripts share this world: they can fake these messages. The app only ever offers to
// save what a message says, for the frame's real site, and the user decides.
(function (send) {
  'use strict';
  const doc = document;
  const { stringify } = JSON;
  const PASSWORD = 'input[type="password"]';
  const USERNAME = /\b(username|email)\b/;
  const PLAIN = /^(text|email|tel)$/;
  // How long a frame watches its password fields go after a submit, and how often.
  const WATCH_MS = 10000;
  const WATCH_EVERY_MS = 500;
  let watcher = 0;

  function shown(input) {
    if (!input.isConnected) return false;
    const box = input.getBoundingClientRect();
    return box.width > 0 && box.height > 0;
  }

  function passwordShown() {
    for (const input of doc.querySelectorAll(PASSWORD)) {
      if (shown(input)) return true;
    }
    return false;
  }

  // The login in `root` (a form, or what holds the fields on a page without one), if its
  // password is filled in. The username: the field that says it is one, or else the last plain field before
  // the first password field.
  function capture(root) {
    const inputs = [...root.querySelectorAll('input')];
    const passwords = inputs.filter((i) => i.type === 'password' && i.value);
    if (!passwords.length) return;
    const first = inputs.indexOf(passwords[0]);
    const user =
      inputs.find((i) => USERNAME.test(i.autocomplete) && PLAIN.test(i.type) && i.value) ||
      inputs
        .slice(0, first)
        .reverse()
        .find((i) => PLAIN.test(i.type) && i.value);
    const password = passwords[passwords.length - 1].value;
    send(stringify({ t: 'vault.submit', username: user ? user.value : '', password }));
    watch();
  }

  function watch() {
    clearInterval(watcher);
    const until = Date.now() + WATCH_MS;
    watcher = setInterval(() => {
      if (!passwordShown()) {
        send(stringify({ t: 'vault.settled', password: false }));
      } else if (Date.now() < until) {
        return;
      }
      clearInterval(watcher);
    }, WATCH_EVERY_MS);
  }

  // The nearest element around `node` that holds a password field: the sign-in's own fields,
  // not another form's on the same page.
  function around(node) {
    let root = node.parentElement;
    while (root && !root.querySelector(PASSWORD)) root = root.parentElement;
    return root;
  }

  doc.addEventListener('submit', (event) => capture(event.target), true);

  // Sign-in pages without a form: the button's click, or Enter in a field. Inside a form, the
  // submit event says it (Enter and a submit button both send one).
  doc.addEventListener(
    'click',
    (event) => {
      const target = event.target instanceof Element ? event.target : null;
      const button = target && target.closest('button, input[type="submit"], [role="button"]');
      const root = button && !button.closest('form') && around(button);
      if (root) capture(root);
    },
    true,
  );
  doc.addEventListener(
    'keydown',
    (event) => {
      const target = event.target;
      const formless = event.key === 'Enter' && target instanceof HTMLInputElement && !target.form;
      const root = formless && around(target);
      if (root) capture(root);
    },
    true,
  );

  // A login field: a password field, or a plain field next to one (in its form, or around it).
  function loginField(target) {
    if (!(target instanceof HTMLInputElement)) return false;
    if (target.type === 'password') return true;
    return PLAIN.test(target.type) && !!(target.form || around(target))?.querySelector(PASSWORD);
  }

  // A contact or address field, by its `autocomplete` token or, without one, its name or id.
  const CONTACT_TOKEN =
    /^(name|given-name|family-name|email|tel|tel-national|street-address|address-line1|address-level1|address-level2|postal-code|country|country-name)$/;
  const CONTACT_NAME = /e-?mail|phone|mobile|first.?name|last.?name|surname|street|address|city|zip|postal|post.?code|country|^name$/;
  function contactField(target) {
    const field =
      (target instanceof HTMLInputElement && PLAIN.test(target.type)) ||
      target instanceof HTMLSelectElement ||
      target instanceof HTMLTextAreaElement;
    if (!field) return false;
    const tokens = (target.autocomplete || '').toLowerCase().split(/\s+/);
    if (CONTACT_TOKEN.test(tokens[tokens.length - 1])) return true;
    return [target.name, target.id].some((word) => CONTACT_NAME.test((word || '').toLowerCase()));
  }

  if (window === window.top) {
    doc.addEventListener(
      'focusin',
      (event) => {
        const login = loginField(event.target);
        if (!login && !contactField(event.target)) return;
        const box = event.target.getBoundingClientRect();
        const [x, y, width, height] = [box.left, box.top, box.width, box.height].map(Math.round);
        const root = event.target.form || around(event.target) || doc;
        const passwords = [...root.querySelectorAll(PASSWORD)];
        const fresh =
          passwords.length > 1 || passwords.some((i) => /\bnew-password\b/.test(i.autocomplete));
        const message = { t: 'vault.focus', x, y, width, height, new: login && fresh };
        send(stringify({ ...message, contact: !login }));
      },
      true,
    );
    doc.addEventListener(
      'focusout',
      (event) => {
        if (loginField(event.target) || contactField(event.target)) {
          send(stringify({ t: 'vault.blur' }));
        }
      },
      true,
    );
    addEventListener('load', () =>
      setTimeout(() => send(stringify({ t: 'vault.settled', password: passwordShown() })), 1000),
    );
  }
})
