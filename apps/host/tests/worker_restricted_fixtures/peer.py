"""Only the managed hook and a controlled mock Pi pipeline. No provider or real tools."""
import os
import sys

# Host test closes stdin after launch and dispatch acknowledgements. exec keeps PID.
sys.stdin.read()
os.execvp("node", ["node", "--input-type=module", "-e", r"""
import fs from 'node:fs';
import crypto from 'node:crypto';
import net from 'node:net';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { strict as assert } from 'node:assert';

const socket = process.env.SAKTI_PI_SOCKET;
const root = path.dirname(socket);
const scenario = process.env.CASE;
const secret = process.env.SAKTI_PI_SECRET;
const {default: install} = await import(pathToFileURL(path.join(root, 'hook.mjs')));
let hook, done;
let name = 'bash';
install({
  on: (key, fn) => { if (key === 'tool_call') hook = fn; if (key === 'tool_result') done = fn; },
  getAllTools: () => [{
    name,
    sourceInfo: scenario === 'custom'
      ? {source: 'extension', path: 'builtin:write'}
      : {source: 'builtin', path: 'builtin:' + name},
  }],
});
assert.equal(typeof hook, 'function');
assert.equal(process.env.SAKTI_PI_SECRET, undefined);
assert.equal(process.env.SAKTI_PI_SOCKET, undefined);
assert.equal(fs.readFileSync(path.join(root, 'ready'), 'utf8'), path.basename(root));

if (scenario.startsWith('bad-')) {
  const frame = {
    action_sha256: crypto.createHash('sha256').update('["builtin:write",{"content":"changed","path":"tracked"}]').digest('hex'),
    args: {content: 'changed', path: 'tracked'},
    context_sha256: fs.readFileSync(path.join(root, 'context'), 'utf8'),
    permission_id: crypto.randomUUID(),
    secret,
    tool: 'builtin:write',
    version: 1,
  };
  if (scenario === 'bad-frame') delete frame.args;
  if (scenario === 'bad-secret') frame.secret = '0'.repeat(64);
  if (scenario === 'bad-hash') frame.action_sha256 = '1'.repeat(64);
  if (scenario === 'bad-context') frame.context_sha256 = '2'.repeat(64);
  const s = net.createConnection(socket);
  s.on('error', () => {});
  s.on('connect', () => s.write(JSON.stringify(frame) + '\n'));
  s.on('data', () => process.exit(9));
  await new Promise(done => s.on('close', done));
  process.exit(10);
}

async function tool(toolName, input) {
  name = toolName;
  const toolCallId = crypto.randomUUID();
  const result = await hook({type: 'tool_call', toolName, toolCallId, input},
                            {cwd: process.cwd()});
  done({toolCallId});
  process.stdout.write((result?.block === true ? 'deny' : 'allow') + '\n');
}

switch (scenario) {
  case 'read': await tool('read', {path: 'tracked', limit: 10}); break;
  case 'edit': await tool('edit', {path: 'tracked', oldText: 'base', newText: 'changed'}); break;
  case 'write':
  case 'custom': await tool('write', {path: 'tracked', content: 'changed'}); break;
  case 'outside': await tool('write', {path: '../tracked', content: 'changed'}); break;
  case 'link': await tool('write', {path: 'link.ignored', content: 'changed'}); break;
  case 'git': await tool('write', {path: '.git', content: 'changed'}); break;
  case 'two':
    await tool('bash', {command: 'first'});
    await tool('bash', {command: 'second'});
    break;
  case 'loss': await tool('bash', {command: 'fixture'}); process.exit(8); break;
  default: await tool('bash', {command: 'fixture'});
}
"""])
