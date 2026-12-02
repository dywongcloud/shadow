// ESM entry for the platform's first-party @vercel/functions package. The
// implementation stays in ONE CommonJS module so `import` and `require`
// resolve to byte-identical behaviour; no state is duplicated here.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const impl = require('./index.cjs');

export const waitUntil = impl.waitUntil;
export const attachDatabasePool = impl.attachDatabasePool;
export const experimental_attachDatabasePool = impl.experimental_attachDatabasePool;
