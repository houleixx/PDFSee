(() => {
  const links = [...document.querySelectorAll('[data-download]')];
  const preferred = document.documentElement.dataset.downloadPlatform;
  const primary = links.find(link => link.dataset.download === preferred);
  // Match keyboard navigation to the visual order set before first paint.
  if (primary) primary.parentElement.prepend(primary);
})();
