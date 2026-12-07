// The web app was a PWA: browsers that installed it still run its service
// worker, which serves its cached build. Their next update check fetches this
// one instead, which drops those caches and unregisters itself.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      for (const key of await caches.keys()) await caches.delete(key);
      await self.registration.unregister();
    })(),
  );
});
