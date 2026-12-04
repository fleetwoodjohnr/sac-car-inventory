// Installable app on phones (HTTPS only). The app needs the dealership computer, so nothing is
// cached for offline use: requests always go to the network.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));
self.addEventListener("fetch", () => {});
