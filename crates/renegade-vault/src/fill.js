// Fills a login into the top frame of a tab (docs/specs/site-data-and-vault.md, "Filling"). The
// app runs it there when the user picks a login (a user gesture: never otherwise), as an
// expression called with the origin the user saw, the username, the password, whether to
// submit ("Sign in as"), and whether the password is a new one (the generator's): then it goes
// in the form's new-password fields only (those marked `new-password`; else all of them, but
// the first of three or more: the current password of a change form), the username is left
// alone, and nothing is sent. It returns what it did: "filled", "submitted", or why it did not.
//
// The safety rules it keeps, on top of the app's (the site matches the login's; the top frame
// only, never a frame inside the page):
// - nothing unless the frame still shows the origin the user picked the login on;
// - never a field that is hidden, off-screen, zero-sized or disabled: a password field of that
//   kind means no fill at all;
// - the fields of the form that has the keyboard, or else of the first password field shown.
(function (origin, username, password, submit, fresh) {
  'use strict';
  if (location.origin !== origin) return 'another origin';
  const doc = document;
  const PASSWORD = 'input[type="password"]';
  const PLAIN = /^(text|email|tel)$/;
  const USERNAME = /\b(username|email)\b/;

  function shown(input) {
    if (!input.isConnected || input.disabled || input.readOnly) return false;
    const box = input.getBoundingClientRect();
    const style = getComputedStyle(input);
    // Inside the document: not pushed past its edges (left: -9999px).
    const [left, top] = [box.left + scrollX, box.top + scrollY];
    const page = doc.documentElement;
    const onScreen =
      left + box.width > 0 &&
      top + box.height > 0 &&
      left < page.scrollWidth &&
      top < page.scrollHeight;
    return (
      box.width > 1 &&
      box.height > 1 &&
      onScreen &&
      style.visibility === 'visible' &&
      Number(style.opacity) > 0.1 &&
      input.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
    );
  }

  function around(node) {
    let root = node.parentElement;
    while (root && !root.querySelector(PASSWORD)) root = root.parentElement;
    return root;
  }

  const active = doc.activeElement;
  const start =
    active instanceof HTMLInputElement && (active.type === 'password' || PLAIN.test(active.type))
      ? active
      : [...doc.querySelectorAll(PASSWORD)].find(shown);
  if (!start) return 'no login form';
  const root = start.form || around(start);
  if (!root) return 'no login form';
  const inputs = [...root.querySelectorAll('input')];
  if (fresh) {
    const all = inputs.filter((i) => i.type === 'password');
    const marked = all.filter((i) => /\bnew-password\b/.test(i.autocomplete));
    const fields = (marked.length ? marked : all.length > 2 ? all.slice(1) : all).filter(shown);
    if (!fields.length) return 'no password field shown';
    for (const field of fields) set(field, password);
    return 'filled';
  }
  const passwordField = inputs.find((i) => i.type === 'password');
  if (!passwordField || !shown(passwordField)) return 'no password field shown';
  const before = inputs.slice(0, inputs.indexOf(passwordField));
  const userField =
    inputs.find((i) => USERNAME.test(i.autocomplete) && PLAIN.test(i.type)) ||
    before.reverse().find((i) => PLAIN.test(i.type));

  function set(input, value) {
    input.focus();
    // The value setter of the element's own kind: pages that track values in a framework see it.
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, value);
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  }
  if (userField && username && shown(userField)) set(userField, username);
  set(passwordField, password);
  if (!submit) return 'filled';
  if (start.form) {
    start.form.requestSubmit();
  } else {
    const button = root.querySelector('button, input[type="submit"], [role="button"]');
    if (!button) return 'filled';
    button.click();
  }
  return 'submitted';
})
