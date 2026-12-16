// Puts the page in dark mode before it is drawn, so it never flashes white first. Loaded as a
// blocking script from index.html; the rest is done by src/lib/theme.ts, which uses the same
// storage key and values.
(function () {
  var theme = null;
  try {
    theme = window.localStorage.getItem("teamtak.theme");
  } catch (e) {
    // Storage blocked: follow the device.
  }
  var dark = theme === "dark" || (theme !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
  if (dark) document.documentElement.classList.add("dark");
  // The browser's own bars on a phone take the colour of the bar at the top of the page (same values as theme.ts).
  var chrome = document.querySelector('meta[name="theme-color"]');
  if (chrome) chrome.setAttribute("content", dark ? "#0b2c1e" : "#123f2b");
})();
