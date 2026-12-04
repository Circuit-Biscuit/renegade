# Scrub's hand check

`index.html` stores one of everything a site keeps (local storage, an IndexedDB record, a Cache Storage entry, a service worker, a cookie for its host and one for its parent domain) and shows what is there. Scrub's acceptance items (docs/specs/site-data-and-vault.md, part 1) are checked with it by hand.

From the repository's root:

```sh
python -m http.server 8766 --bind 127.0.0.1
cargo run -p renegade-app -- --profile=profile "--host-resolver-rules=MAP *.scrub.test 127.0.0.1" --unsafely-treat-insecure-origin-as-secure=http://www.scrub.test:8766 http://www.scrub.test:8766/tests/scrub/
```

The host name gives the page a parent domain (`scrub.test`) to set a cookie on; the second switch lets it register a service worker over plain HTTP.

1. **Store**, then **Check**: everything is there, with the cookies `host=1; domain=1`.
2. **Scrub** (the button): the page loads again; **Check** shows nothing stored and both cookies.
3. **Store**, then the arrow, **Sign out**, **Scrub and reload**: **Check** shows everything stored and no cookie.
