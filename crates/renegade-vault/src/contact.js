// Fills saved details (an identity) into an address or contact form, in the top frame of a tab
// (docs/specs/site-data-and-vault.md, "Filling"). The app runs it when the user picks the details
// in the list under a field (a user gesture: never otherwise), as an expression called with the
// origin the user saw and the details. It fills the shown fields of the form with the keyboard,
// each by what it asks for, and sends nothing: the user sees every field before sending. It
// returns how many fields it filled, or why it filled none.
(function (origin, details) {
  'use strict';
  if (location.origin !== origin) return 'another origin';
  const doc = document;
  const FIELDS = 'input, select, textarea';
  const TEXT = /^(text|email|tel|search|)$/;

  // What a field asks for: its `autocomplete` token, else what its name or id says.
  const GUESSES = [
    ['email', /e-?mail/],
    ['tel', /phone|mobile|\btel/],
    ['given-name', /first.?name|given.?name|fname|forename/],
    ['family-name', /last.?name|surname|family.?name|lname/],
    ['postal-code', /zip|postal|post.?code/],
    ['address-line2', /address.?(line)?.?2|addr2/],
    ['street-address', /street|address.?(line)?.?1|addr1|^address$/],
    ['address-level2', /city|town|locality/],
    ['address-level1', /state|province|region|county/],
    ['country', /country/],
    ['name', /^(full.?)?name$/],
  ];
  function asks(field) {
    const tokens = (field.autocomplete || '').toLowerCase().split(/\s+/);
    const token = tokens[tokens.length - 1];
    if (token && token !== 'on' && token !== 'off') return token;
    const said = `${field.name} ${field.id}`.toLowerCase();
    for (const [kind, pattern] of GUESSES) {
      if (said.split(' ').some((word) => pattern.test(word))) return kind;
    }
    return '';
  }

  const full = [details.given_name, details.family_name].filter(Boolean).join(' ');
  const VALUES = {
    name: full,
    'given-name': details.given_name,
    'family-name': details.family_name,
    email: details.email,
    tel: details.phone,
    'tel-national': details.phone,
    'street-address': details.street,
    'address-line1': details.street,
    'address-level2': details.city,
    'postal-code': details.postcode,
    'address-level1': details.region,
    country: details.country,
    'country-name': details.country,
  };

  // The same test as fill.js: never a hidden, off-screen, zero-sized or transparent field.
  function shown(field) {
    if (!field.isConnected || field.disabled || field.readOnly) return false;
    const box = field.getBoundingClientRect();
    const style = getComputedStyle(field);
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
      field.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
    );
  }

  function set(field, value) {
    if (field instanceof HTMLSelectElement) {
      const want = value.toLowerCase();
      const option = [...field.options].find(
        (o) => o.value.toLowerCase() === want || o.text.trim().toLowerCase() === want,
      );
      if (!option) return false;
      field.value = option.value;
    } else {
      const kind = field instanceof HTMLTextAreaElement ? HTMLTextAreaElement : HTMLInputElement;
      Object.getOwnPropertyDescriptor(kind.prototype, 'value').set.call(field, value);
      field.dispatchEvent(new Event('input', { bubbles: true }));
    }
    field.dispatchEvent(new Event('change', { bubbles: true }));
    return true;
  }

  const start = doc.activeElement;
  if (!(start instanceof Element) || !start.matches(FIELDS)) return 'no form';
  // The form, or the nearest element around the field that holds another field too.
  let root = start.form || start.parentElement;
  while (root && !start.form && root.querySelectorAll(FIELDS).length < 2) root = root.parentElement;
  if (!root) return 'no form';
  let filled = 0;
  for (const field of root.querySelectorAll(FIELDS)) {
    if (field instanceof HTMLInputElement && !TEXT.test(field.type)) continue;
    const value = VALUES[asks(field)];
    if (value && shown(field) && set(field, value)) filled += 1;
  }
  return filled ? `filled ${filled}` : 'nothing to fill';
})
