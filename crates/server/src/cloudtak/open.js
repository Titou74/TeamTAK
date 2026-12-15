// Runs on CloudTAK's address, in the page TeamTAK opens there. It trades the one-time code found
// after the # for the session TeamTAK opened in CloudTAK, puts it where CloudTAK's pages look for
// theirs, and goes to the map.
//
// CloudTAK keeps its session in localStorage, through Capacitor's Preferences (the keys start with
// "CapacitorStorage."), and the person's data in IndexedDB. Checked on CloudTAK 14.17.2: to check
// again at each version (docs/testing.md).
(async () => {
  const PREFIX = "CapacitorStorage.";
  // The account whose data this browser holds. CloudTAK empties localStorage when somebody signs
  // out or signs in as somebody else, and this goes with the rest.
  const OWNER = "teamtak.account";

  const show = (state) => {
    for (const element of document.querySelectorAll("[data-state]")) element.hidden = element.dataset.state !== state;
  };

  // Deletes a database; false when another tab keeps it open.
  const deleteDatabase = (name) =>
    new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase(name);
      const timer = setTimeout(() => resolve(false), 5000);
      const settle = (end) => () => {
        clearTimeout(timer);
        end();
      };
      request.onsuccess = settle(() => resolve(true));
      request.onerror = settle(() => reject(request.error));
    });

  // Opened again in this same tab while it shows a failure: only what follows the # changes, which
  // alone does not load the page again.
  addEventListener("hashchange", () => location.reload());

  const code = location.hash.slice(1);
  // Out of the address bar and of the history.
  history.replaceState(null, "", location.pathname + location.search);
  if (!code) return show("expired");

  try {
    const response = await fetch("session", {
      method: "POST",
      headers: { "content-type": "application/json", "x-requested-with": "teamtak" },
      body: JSON.stringify({ code }),
    });
    if (response.status === 404) return show("expired");
    if (!response.ok) throw new Error(`the session could not be fetched: ${response.status}`);
    const session = await response.json();

    // Another account's map items, chats and settings must not show under this one.
    if (localStorage.getItem(OWNER) !== session.email) {
      const databases = await indexedDB.databases();
      const deleted = await Promise.all(databases.map((database) => deleteDatabase(database.name)));
      if (deleted.includes(false)) return show("blocked");
    }
    localStorage.clear();
    sessionStorage.clear();
    localStorage.setItem(`${PREFIX}token`, session.token);
    localStorage.setItem(`${PREFIX}refresh`, session.refresh);
    localStorage.setItem(`${PREFIX}sessionId`, session.session);
    localStorage.setItem(OWNER, session.email);
    location.replace("/");
  } catch (error) {
    console.error(error);
    show("failed");
  }
})();
