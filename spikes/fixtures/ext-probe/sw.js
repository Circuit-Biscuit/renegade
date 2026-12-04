// Service worker of the probe extension. Every result goes to the spike's local server,
// because a service worker's console does not reach the embedder.
const SERVER = 'http://127.0.0.1:47815';

const report = (what, data) =>
  fetch(SERVER + '/report', {
    method: 'POST',
    body: JSON.stringify({ from: 'sw', what, extensionId: chrome.runtime.id, data }),
  }).catch(() => {});

const attempt = async (name, fn) => {
  try {
    return { [name]: await fn() };
  } catch (error) {
    return { [name]: 'ERROR ' + (error && error.message ? error.message : String(error)) };
  }
};

// Which API namespaces exist at all in this build.
report('namespaces', Object.keys(chrome).sort());

// Badge for the toolbar action, so the embedder has something dynamic to read.
chrome.action.setBadgeText({ text: '42' });
chrome.action.setBadgeBackgroundColor({ color: '#c03020' });

chrome.runtime.onInstalled.addListener(async details => {
  const results = Object.assign(
    { reason: details.reason },
    await attempt('storage', async () => {
      await chrome.storage.local.set({ installedAt: Date.now() });
      return Object.keys(await chrome.storage.local.get(null));
    }),
    await attempt('dynamicRule', async () => {
      await chrome.declarativeNetRequest.updateDynamicRules({
        removeRuleIds: [100],
        addRules: [{ id: 100, priority: 1, action: { type: 'block' }, condition: { urlFilter: 'blocked-by-dynamic-rule', resourceTypes: ['xmlhttprequest'] } }],
      });
      return (await chrome.declarativeNetRequest.getDynamicRules()).map(rule => rule.id);
    }),
    await attempt('badge', () => chrome.action.getBadgeText({})),
    await attempt('popup', () => chrome.action.getPopup({})),
  );
  report('installed', results);
});

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  (async () => {
    const tabId = sender.tab ? sender.tab.id : null;
    const results = Object.assign(
      { pane: message.pane, senderTabId: tabId, senderUrl: sender.url, frameId: sender.frameId },
      await attempt('tabsQuery', async () =>
        (await chrome.tabs.query({})).map(tab => ({ id: tab.id, url: tab.url, active: tab.active, windowId: tab.windowId }))),
      await attempt('windows', async () => (await chrome.windows.getAll()).map(w => ({ id: w.id, type: w.type }))),
      await attempt('storageVisits', async () => (await chrome.storage.local.get('visits')).visits || 0),
      await attempt('scripting', async () => {
        if (tabId === null || tabId < 0) return 'no tab id';
        const [result] = await chrome.scripting.executeScript({
          target: { tabId, frameIds: [sender.frameId || 0] },
          func: () => { document.documentElement.dataset.renegadeScripting = 'set by chrome.scripting'; return location.href; },
        });
        return result.result;
      }),
      await attempt('matchedRules', async () => {
        if (tabId === null || tabId < 0) return 'no tab id';
        return (await chrome.declarativeNetRequest.getMatchedRules({ tabId })).rulesMatchedInfo.map(info => info.rule.ruleId);
      }),
    );
    report('message', results);
    sendResponse({ reply: 'pong from service worker', tabId });

    // Side effects, only when the page asks for them: open the options page and a new tab.
    if (message.actions) {
      report('actions', Object.assign(
        await attempt('openOptionsPage', () => chrome.runtime.openOptionsPage().then(() => 'called')),
        await attempt('tabsCreate', async () => (await chrome.tabs.create({ url: SERVER + '/created-by-extension.html' })).id),
      ));
    }
  })();
  return true;
});

// The popup and the options page ask through here too.
chrome.runtime.onConnect.addListener(port => port.postMessage({ hello: 'from service worker' }));
