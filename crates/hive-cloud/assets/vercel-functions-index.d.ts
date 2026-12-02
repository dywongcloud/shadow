declare module '@vercel/functions' {
  /** Keep this instance alive until `promise` settles. */
  export function waitUntil(promise: Promise<unknown>): void;
  /**
   * Release idle pool clients before the instance is suspended by holding a
   * short platform lease after each client release. Supports pg, mysql,
   * mysql2/mariadb, MongoDB, Redis and pools with an explicit idleTimeout.
   */
  export function attachDatabasePool<T>(pool: T): T;
  /** Alias of attachDatabasePool. */
  export function experimental_attachDatabasePool<T>(pool: T): T;
}
