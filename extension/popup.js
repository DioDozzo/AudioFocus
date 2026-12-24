const api = globalThis.browser ?? globalThis.chrome;
const box = document.querySelector("#pauseOtherTabs");
const sites = document.querySelector("#siteAccess");
document.querySelector("#version").textContent = api.runtime.getManifest().version;

api.permissions.contains({ origins: ["<all_urls>"] }).then((ok) => {
    sites.checked = ok;
});

api.storage.local.get("pauseOtherTabs").then((data) => {
    box.checked = data.pauseOtherTabs !== false;
});

box.addEventListener("change", () => {
    api.storage.local.set({ pauseOtherTabs: box.checked });
});

sites.addEventListener("change", () => {
    const origins = { origins: ["<all_urls>"] };

    if (sites.checked) {
        api.permissions.request(origins).then((ok) => {
            sites.checked = ok;
            console.log("[AudioFocus] permission granted?", ok);
        });
    } else {
        // Arc/Chrome refuse: there, site access is changed from the browser's extensions page
        api.permissions.remove(origins).then(
            (removed) => { sites.checked = !removed; },
            () => { sites.checked = true; }
        );
    }
});