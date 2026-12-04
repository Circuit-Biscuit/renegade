// Shared by every context (window, iframe, worker): what the identity APIs answer here.
self.renegadeProbe = async () => {
  const data = navigator.userAgentData;
  const high = data ? await data.getHighEntropyValues(['platformVersion', 'architecture', 'fullVersionList']) : null;
  const options = Intl.DateTimeFormat().resolvedOptions();
  return {
    ua: navigator.userAgent.replace('Mozilla/5.0 ', '').replace(' AppleWebKit/537.36 (KHTML, like Gecko)', '').replace(' Safari/537.36', ''),
    uaData: high && {
      brands: high.brands.map(b => b.brand + ' ' + b.version).join(', '),
      platform: high.platform, platformVersion: high.platformVersion, architecture: high.architecture,
    },
    platform: navigator.platform,
    languages: navigator.languages.join(','),
    locale: options.locale,
    timeZone: options.timeZone,
    cores: navigator.hardwareConcurrency,
  };
};
