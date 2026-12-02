// hive native @vercel/functions compatibility: attachDatabasePool + waitUntil.
//
// Staged into every Node serverless/hybrid deployment by the platform build
// lane. This is a FIRST-PARTY implementation, not a copy of Vercel's package:
// a project-installed @vercel/functions always wins (the preload's module
// fallback fires only when resolution fails).
//
// Why this exists: a database pool closes idle clients on a timer. On a
// compute platform that suspends or drains instances, that timer can be cut
// short and idle connections leak against the pooler's max-connection limit.
// Our Fluid instances are held by the x-fluid-wait-until-ms lease header that
// after-shim.cjs declares through waitUntil(). attachDatabasePool schedules a
// timer slightly longer than the pool's own idle timeout and calls waitUntil()
// on it, so the instance stays alive until the pool's idle timer has fired.
//
// Scope: Node only. Never throws on a missing request scope, never keeps a
// request open for the whole maxDuration, and never calls pool.end() (which
// would break in-flight queries). Releasing idle clients is the pool's job.
'use strict';

const SYM = Symbol.for('@next/request-context');
const DEFAULT_IDLE_MS = 10000;
const MAX_WAIT_MS = 300000;

function requestStore() {
  try {
    const ctx = globalThis[SYM];
    return ctx && typeof ctx.get === 'function' ? ctx.get() : null;
  } catch (e) {
    return null;
  }
}

function maxWaitMs() {
  const raw = parseInt(process.env.HIVE_AFTER_MAX_MS || '', 10);
  return Number.isFinite(raw) && raw > 0 ? Math.min(raw, MAX_WAIT_MS) : MAX_WAIT_MS;
}

// Public waitUntil: delegate to the platform request-scoped waitUntil when one
// exists, otherwise observe the promise so a rejected background task never
// becomes an unhandled rejection. Never throws, including outside a request.
function waitUntil(promise, keepAliveMs) {
  const store = requestStore();
  if (store && typeof store.waitUntil === 'function') {
    store.waitUntil(promise, keepAliveMs);
    return;
  }
  observe(promise);
}

function observe(promise) {
  try {
    if (promise && typeof promise.then === 'function') {
      promise.then(undefined, () => {});
    }
  } catch (e) {}
}

// Mirrors the idle-timeout shapes Vercel documents: pg, mysql, mysql2/mariadb,
// MongoDB, Redis and generic pools with an explicit idleTimeout/poolTimeout.
function getIdleTimeout(pool) {
  const o = pool && pool.options;
  if (o) {
    if ('idleTimeoutMillis' in o) {
      return typeof o.idleTimeoutMillis === 'number' ? o.idleTimeoutMillis : DEFAULT_IDLE_MS;
    }
    if ('maxIdleTimeMS' in o) {
      return typeof o.maxIdleTimeMS === 'number' ? o.maxIdleTimeMS : 0;
    }
    if ('status' in pool) return 5000;
    if (typeof pool.connect === 'function' && typeof pool.execute === 'function') return 30000;
  }
  const c = pool && pool.config;
  if (c) {
    if (c.connectionConfig) return c.connectionConfig.idleTimeout || 60000;
    if ('idleTimeout' in c) {
      return typeof c.idleTimeout === 'number' ? c.idleTimeout : 60000;
    }
  }
  if (pool && 'poolTimeout' in pool) {
    return typeof pool.poolTimeout === 'number' ? pool.poolTimeout : 60000;
  }
  if (pool && 'idleTimeout' in pool) {
    return typeof pool.idleTimeout === 'number' ? pool.idleTimeout : 0;
  }
  return DEFAULT_IDLE_MS;
}

const attachedPools = new WeakSet();
const pendingTimers = new WeakMap();

// ONE primitive: one timer per pool, rescheduled on each release, bounded by
// the function's maxDuration. The promise passed to waitUntil keeps the lease
// alive for exactly this window, not for the whole maxDuration. `store` is the
// request scope that acquired the client; when its headers are already sent,
// declaring a lease is impossible and the promise is merely observed.
function holdUntilIdle(pool, store) {
  if (!store || typeof store.waitUntil !== 'function') {
    return;
  }
  const previous = pendingTimers.get(pool);
  if (previous) {
    clearTimeout(previous.timeout);
    previous.resolve();
  }
  const idle = Math.max(0, getIdleTimeout(pool));
  const waitTime = Math.max(100, Math.min(idle + 100, maxWaitMs() - 1000));
  let declared = false;
  const promise = new Promise((resolve) => {
    const timeout = setTimeout(() => {
      const current = pendingTimers.get(pool);
      if (current && current.timeout === timeout) pendingTimers.delete(pool);
      resolve();
    }, waitTime);
    pendingTimers.set(pool, { timeout, resolve });
  });
  try {
    store.waitUntil(promise, waitTime + 1000);
    declared = true;
  } catch (e) {}
  if (!declared) observe(promise);
}

// pg: wrap connect() so the request scope that acquired a client is the one
// whose lease is extended when that client is released. Other drivers fire
// their release event inside the request's async context already.
function trackPgRequests(pool) {
  if (typeof pool.connect !== 'function') return null;
  const requests = new WeakMap();
  const connect = pool.connect.bind(pool);
  pool.connect = function hiveConnect(callback) {
    const store = requestStore();
    if (typeof callback === 'function') {
      return connect(function (...args) {
        const client = args[1];
        if (!args[0] && client && store) requests.set(client, store);
        return callback.apply(this, args);
      });
    }
    return connect().then((client) => {
      if (client && store) requests.set(client, store);
      return client;
    });
  };
  return requests;
}

function attachDatabasePool(pool) {
  if (!pool || (typeof pool !== 'object' && typeof pool !== 'function')) {
    throw new TypeError('attachDatabasePool(pool): pool must be an object');
  }
  if (attachedPools.has(pool)) return pool;

  const on = typeof pool.on === 'function' ? pool.on.bind(pool) : null;
  const o = pool.options;
  const c = pool.config;
  let listened = false;

  if (on && o && 'idleTimeoutMillis' in o) {
    const requests = trackPgRequests(pool);
    on('release', (_error, client) => {
      const store = requests && client ? requests.get(client) : null;
      if (requests && client) requests.delete(client);
      holdUntilIdle(pool, store || requestStore());
    });
    listened = true;
  } else if (on && c && c.connectionConfig) {
    on('release', () => holdUntilIdle(pool, requestStore()));
    listened = true;
  } else if (on && c && 'idleTimeout' in c) {
    on('release', () => holdUntilIdle(pool, requestStore()));
    listened = true;
  } else if (on && o && 'maxIdleTimeMS' in o) {
    on('connectionCheckedOut', () => holdUntilIdle(pool, requestStore()));
    listened = true;
  } else if (on && o && 'socket' in o) {
    on('end', () => holdUntilIdle(pool, requestStore()));
    listened = true;
  }

  if (!listened) {
    // Honest refusal: silently accepting an unknown shape would advertise
    // connection management the platform cannot perform.
    throw new Error('attachDatabasePool(pool): unsupported database pool type');
  }
  attachedPools.add(pool);
  return pool;
}

module.exports = {
  waitUntil,
  attachDatabasePool,
  experimental_attachDatabasePool: attachDatabasePool,
};
