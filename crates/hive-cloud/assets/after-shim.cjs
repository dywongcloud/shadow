// hive after()/waitUntil runtime support — injected into Node-runtime deployments
// via NODE_OPTIONS=--require. Also the platform's NATIVE @vercel/functions
// compatibility layer (attachDatabasePool / waitUntil / request context).
//
// Next.js `after()` (and any code that wants a platform keep-alive) looks up a
// platform waitUntil at:
//     globalThis[Symbol.for('@next/request-context')].get().waitUntil
// Next accesses it AT after() call-time (during request handling, before the
// response headers flush), per the Next.js docs "supporting after for serverless
// platforms". This shim provides that primitive backed by an AsyncLocalStorage
// scoped per request, and signals the platform to keep the instance warm by
// emitting the `x-fluid-wait-until-ms` response header — the exact keep-alive
// convention the fluid tunnel/gateway already honor (the header is read + stripped
// guest-side and the gateway holds the instance lease that long after the response
// drains, so background work isn't torn down).
//
// @vercel/functions reads the SAME shape from
//     globalThis[Symbol.for('@vercel/request-context')].get()
// for `waitUntil()` and `getDeadline()`. Installing that symbol here makes an
// app's real, project-installed @vercel/functions work natively on this platform.
// For apps that never installed it, the `Module._load` fallback below resolves
// the specifier to the first-party `.hive-vercel-functions.cjs` instead.
'use strict';
try {
  const http = require('http');
  const path = require('path');
  const Module = require('module');
  const { AsyncLocalStorage } = require('async_hooks');
  const als = new AsyncLocalStorage();
  const NEXT_SYM = Symbol.for('@next/request-context');
  const VERCEL_SYM = Symbol.for('@vercel/request-context');
  const VERCEL_SPECIFIER = '@vercel/functions';
  const VERCEL_SHIM_FILE = '.hive-vercel-functions.cjs';

  // Keep-alive window (ms) the platform grants for background work — the
  // function's configured maxDuration (HIVE_AFTER_MAX_MS), default 300s.
  const MAX_MS = Math.max(0, parseInt(process.env.HIVE_AFTER_MAX_MS || '300000', 10) || 300000);

  // Next.js reads `.get().waitUntil` off this global. Only install if absent so
  // a real platform adapter that set it first always wins. The SAME store backs
  // @vercel/functions: `getContext()` reads `waitUntil` and `deadline` from it.
  if (!globalThis[NEXT_SYM]) {
    globalThis[NEXT_SYM] = { get: () => als.getStore() };
  }
  if (!globalThis[VERCEL_SYM]) {
    globalThis[VERCEL_SYM] = { get: () => als.getStore() };
  }

  function observe(promise) {
    try {
      if (promise && typeof promise.then === 'function') {
        promise.then(undefined, () => {});
      }
    } catch (e) {}
  }

  // Run every incoming request inside an ALS store carrying a waitUntil bound to
  // THIS response. Patch http.Server.prototype.emit at the prototype level before
  // the app (Next) creates its server, so every server is covered. AsyncLocalStorage
  // propagates the store through the async request lifecycle started within emit.
  const origEmit = http.Server.prototype.emit;
  http.Server.prototype.emit = function emit(type) {
    if (type !== 'request') return origEmit.apply(this, arguments);
    const res = arguments[2];
    // Monotonic: a later, longer keep-alive may RAISE the declared window, but a
    // shorter one must never lower a window already promised by after().
    let declaredMs = 0;
    const store = {
      // Epoch ms, the shape @vercel/functions' getDeadline() expects.
      deadline: Date.now() + MAX_MS,
      // `keepAliveMs` is optional and bounded. A database pool idle timer asks
      // for only idleTimeout+1s, NOT the whole maxDuration: holding the lease
      // for minutes per released client would defeat the point of the fix.
      waitUntil(promise, keepAliveMs) {
        observe(promise);
        const requested = Number(keepAliveMs);
        const ms = Number.isFinite(requested) && requested > 0
          ? Math.min(requested, MAX_MS)
          : MAX_MS;
        if (ms > declaredMs && res && !res.headersSent && MAX_MS > 0) {
          try {
            res.setHeader('x-fluid-wait-until-ms', String(ms));
            declaredMs = ms;
          } catch (e) {}
        }
      },
    };
    return als.run(store, () => origEmit.apply(this, arguments));
  };

  // Resolve `@vercel/functions` natively. A project-installed package keeps ALL
  // of its exports (geolocation, ipAddress, getEnv, OIDC, ...); only the three
  // lifecycle functions are layered with the platform's implementations so that
  // connection pools are released through OUR lease, not Vercel's runtime hook.
  // When the package is absent, the first-party shim supplies them instead.
  // Reentrancy guard: the original loader may itself require() this specifier.
  const origLoad = Module._load;
  let resolvingVercel = false;
  Module._load = function hiveLoad(request, parent, isMain) {
    if (request !== VERCEL_SPECIFIER || resolvingVercel) {
      return origLoad.apply(this, arguments);
    }
    resolvingVercel = true;
    let real = null;
    let missing = null;
    try {
      real = origLoad.call(this, request, parent, isMain);
    } catch (error) {
      // Only a missing @vercel/functions is a fallback. A broken transitive
      // dependency of an INSTALLED package is a real error and must surface.
      if (!error || error.code !== 'MODULE_NOT_FOUND'
          || !String(error.message || '').includes(VERCEL_SPECIFIER)) {
        resolvingVercel = false;
        throw error;
      }
      missing = error;
    }
    resolvingVercel = false;
    const native = loadNativeShim();
    // Without a staged platform shim there is nothing to layer: never replace
    // an installed package's lifecycle functions with stubs, and never invent
    // a module that silently claims connection management it cannot perform.
    if (!native) {
      if (missing) throw missing;
      return real;
    }
    if (!real) return native;
    const merged = Object.create(null);
    for (const key of Object.keys(real)) {
      merged[key] = real[key];
    }
    for (const key of Object.keys(native)) {
      merged[key] = native[key];
    }
    return merged;
  };

  function loadNativeShim() {
    const candidate = path.join(__dirname, VERCEL_SHIM_FILE);
    try {
      return origLoad.call(Module, candidate, module, false);
    } catch (e) {
      return null;
    }
  }
} catch (e) {
  // Never break a deployment because of the shim.
}
