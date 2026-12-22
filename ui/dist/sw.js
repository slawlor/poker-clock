// Generated from ui/sw.ts by npm run build.
// Poker Clock service worker.
//
// Strategy:
// - Navigations are network-first, so a running server always serves
//   fresh pages (no stale UI after an upgrade). When the server is
//   unreachable, the precached offline page explains why.
// - Static shell assets (/static/*, manifest, icons) are
//   stale-while-revalidate: instant from cache, refreshed in the
//   background for next time.
// - /api/ and /ws/ are never intercepted or cached. Tournament state
//   must always come from the server, live.
//
// Bump VERSION whenever the shell asset list changes; old caches are
// deleted on activate. skipWaiting + clients.claim mean a new worker
// takes over immediately instead of waiting for every tab to close.
// The server sends this file with Cache-Control: no-cache, so browsers
// check for a new worker on every navigation.
"use strict";
const worker = self;
const VERSION = "v5";
const CACHE = `poker-clock-shell-${VERSION}`;
const OFFLINE_URL = "/offline.html";
const SHELL = [
    OFFLINE_URL,
    "/manifest.webmanifest",
    "/static/app.css",
    "/static/app.js",
    "/static/structure.js",
    "/static/help.js",
    "/static/icons/icon-192.png",
    "/static/icons/icon-512.png",
    "/static/icons/icon-maskable-512.png",
    "/static/icons/apple-touch-icon.png",
];
worker.addEventListener("install", (event) => {
    event.waitUntil(caches
        .open(CACHE)
        .then((cache) => cache.addAll(SHELL))
        .then(() => worker.skipWaiting()));
});
worker.addEventListener("activate", (event) => {
    event.waitUntil(caches
        .keys()
        .then((keys) => Promise.all(keys.filter((k) => k.startsWith("poker-clock-shell-") && k !== CACHE).map((k) => caches.delete(k))))
        .then(() => worker.clients.claim()));
});
worker.addEventListener("fetch", (event) => {
    const request = event.request;
    if (request.method !== "GET")
        return;
    const url = new URL(request.url);
    if (url.origin !== worker.location.origin)
        return;
    // Live data is never cached: API responses and the clock WebSocket
    // (WebSockets don't pass through fetch handlers, but be explicit).
    if (url.pathname.startsWith("/api/") || url.pathname.startsWith("/ws/"))
        return;
    if (request.mode === "navigate") {
        event.respondWith(fetch(request).catch(async () => {
            const cache = await caches.open(CACHE);
            const offline = await cache.match(OFFLINE_URL);
            return (offline ||
                new Response("Poker Clock server unreachable", {
                    status: 503,
                    headers: { "Content-Type": "text/plain; charset=utf-8" },
                }));
        }));
        return;
    }
    if (url.pathname.startsWith("/static/") ||
        url.pathname === "/manifest.webmanifest") {
        event.respondWith(caches.open(CACHE).then(async (cache) => {
            const cached = await cache.match(request);
            const refresh = fetch(request)
                .then((response) => {
                if (response.ok)
                    cache.put(request, response.clone());
                return response;
            })
                .catch(() => cached || Response.error());
            return cached || refresh;
        }));
    }
    // Everything else (favicon, CSV downloads, ...) goes straight to
    // the network untouched.
});
