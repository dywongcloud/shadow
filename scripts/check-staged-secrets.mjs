#!/usr/bin/env node
// Scan a unified diff on stdin for credential-shaped assignments in ADDED lines.
// The caller supplies the staged diff through gm.git_diff({staged:true}); this
// script never invokes git and never prints the matched value.
import { readFileSync } from 'node:fs';

const diff = readFileSync(0, 'utf8');
const added = diff.split('\n').filter((line) => line.startsWith('+') && !line.startsWith('+++'));
const rules = [
  ['hive-fleet-secret', /HIVE_(SECRET_KEY|JWT_SECRET|INTERNAL_TOKEN)\\s*[=:]/],
  ['private-key', /BEGIN [A-Z ]+PRIVATE KEY/],
  ['assigned-credential', /(api[_-]?key|client[_-]?secret|access[_-]?token|refresh[_-]?token|password|passwd|pwd)\\s*[=:]\\s*[\\x27\\x22][^\\x27\\x22]+[\\x27\\x22]/i],
  ['bearer', /bearer\\s+[A-Za-z0-9._-]{20,}/i],
  ['github-token', /(ghp_|gho_|ghu_|ghs_|ghr_|github_pat_)[A-Za-z0-9_]+/i],
  ['aws-key', /(AKIA|ASIA)[A-Z0-9]{16}/],
  ['openai-key', /sk-[A-Za-z0-9]{20,}/],
];
const hits = [];
for (const line of added) {
  for (const [name, re] of rules) {
    if (re.test(line)) hits.push(name);
  }
}
if (hits.length > 0) {
  console.log('RESULT: FAIL');
  console.log('secret_shapes=' + [...new Set(hits)].sort().join(','));
  process.exit(1);
}
console.log('RESULT: PASS');
console.log('added_lines=' + added.length);
