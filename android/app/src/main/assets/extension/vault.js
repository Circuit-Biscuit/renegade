// The vault's page agent in GeckoView (docs/specs/android.md, "Vault"). `vault-lib.js`, made at
// build time, holds the desktop's own `agent.js` (AGENT) and `fill.js` (FILL). This content
// script runs them in its own world, which the page's scripts cannot reach, and passes what the
// agent says to the app. When a login field takes the keyboard, the app answers once the user
// picks a login (or never): then FILL fills it, if the frame still shows the origin it was picked on.
AGENT(async (message) => {
  let reply;
  try {
    reply = await browser.runtime.sendNativeMessage("vault", message);
  } catch (e) {
    return; // the app is not listening yet
  }
  if (typeof reply !== "string") return;
  const { origin, username, password } = JSON.parse(reply);
  FILL(origin, username, password, false, false);
});
