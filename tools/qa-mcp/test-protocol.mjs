#!/usr/bin/env node
import assert from 'node:assert/strict';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

import {
	TOOLS,
	createSessionManager,
	findFreePort,
	handleJsonRpcMessage,
	killProcessTreeSync,
	offlinePlayerUuid,
	sanitizeId,
} from './server.mjs';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const SERVER_PATH = path.join(__dirname, 'server.mjs');

const EXPECTED_TOOLS = [
	'qa_start_server',
	'qa_stop_server',
	'qa_spawn_client',
	'qa_stop_client',
	'qa_list_instances',
	'qa_connect',
	'qa_command',
	'qa_control',
	'qa_look',
	'qa_state',
	'qa_wait',
	'qa_screenshot',
];

function isAlive(pid) {
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
}

async function testOfflineUuid() {
	assert.equal(offlinePlayerUuid('Player375'), '3bdd7bc1-57b3-3ed1-a14e-cc7341dec1b1');
	assert.equal(offlinePlayerUuid('Player536'), '8cfc5391-e37d-328f-a689-9b5f6c4663f5');
	assert.equal(offlinePlayerUuid('Player811'), '004652a1-10cb-3d6a-84b1-92d0322911a0');

	const seen = new Set();
	for (let i = 1; i <= 8; i++) {
		const u = offlinePlayerUuid(`QaBot${i}`);
		assert.match(u, /^[0-9a-f]{8}-[0-9a-f]{4}-3[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
		assert.ok(!seen.has(u));
		seen.add(u);
	}
	assert.throws(() => sanitizeId('../escape', 'fallback'));
	assert.equal(sanitizeId('client-1', 'fallback'), 'client-1');
	console.log('PASS: offline UUID & id sanitization');
}

async function testStdioMcpProtocol() {
	const child = spawn(process.execPath, [SERVER_PATH], {
		stdio: ['pipe', 'pipe', 'pipe'],
		windowsHide: true,
	});
	const stderrChunks = [];
	child.stderr.on('data', d => stderrChunks.push(d.toString('utf8')));

	const rl = readline.createInterface({ input: child.stdout, crlfDelay: Infinity });
	const lineQueue = [];
	const waiters = [];
	rl.on('line', line => {
		if (waiters.length > 0) {
			waiters.shift()(line);
		} else {
			lineQueue.push(line);
		}
	});

	const nextJson = () => new Promise((resolve, reject) => {
		const timer = setTimeout(() => reject(new Error(`Timed out waiting for MCP line. stderr=${stderrChunks.join('')}`)), 5000);
		const finish = raw => {
			clearTimeout(timer);
			resolve(JSON.parse(raw));
		};
		if (lineQueue.length > 0) {
			finish(lineQueue.shift());
		} else {
			waiters.push(finish);
		}
	});

	const sendRaw = str => child.stdin.write(`${str}\n`);
	const send = obj => sendRaw(JSON.stringify(obj));

	// 1. initialize
	send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2024-11-05', clientInfo: { name: 'test', version: '1' } } });
	const initResp = await nextJson();
	assert.equal(initResp.id, 1);
	assert.equal(initResp.result.serverInfo.name, 'sector0-qa');
	assert.equal(initResp.result.protocolVersion, '2024-11-05');
	assert.ok(initResp.result.capabilities.tools);

	// 2. notifications/initialized (must emit nothing) + ping (id:2)
	send({ jsonrpc: '2.0', method: 'notifications/initialized' });
	send({ jsonrpc: '2.0', id: 2, method: 'ping' });
	const pingResp = await nextJson();
	assert.equal(pingResp.id, 2);
	assert.deepEqual(pingResp.result, {});

	// 3. tools/list
	send({ jsonrpc: '2.0', id: 3, method: 'tools/list' });
	const listResp = await nextJson();
	assert.equal(listResp.id, 3);
	const names = listResp.result.tools.map(t => t.name);
	assert.deepEqual(names, EXPECTED_TOOLS);
	for (const t of listResp.result.tools) {
		assert.equal(t.inputSchema.type, 'object');
	}

	// 4. Parse error (-32700)
	sendRaw('{not-valid-json');
	const parseErr = await nextJson();
	assert.equal(parseErr.error.code, -32700);

	// 5. Unknown method (-32601)
	send({ jsonrpc: '2.0', id: 4, method: 'does/not/exist' });
	const methodErr = await nextJson();
	assert.equal(methodErr.id, 4);
	assert.equal(methodErr.error.code, -32601);

	// 6. Unknown tool (-32602)
	send({ jsonrpc: '2.0', id: 5, method: 'tools/call', params: { name: 'qa_nonexistent', arguments: {} } });
	const toolErr = await nextJson();
	assert.equal(toolErr.id, 5);
	assert.equal(toolErr.error.code, -32602);

	// 7. qa_list_instances succeeds
	send({ jsonrpc: '2.0', id: 6, method: 'tools/call', params: { name: 'qa_list_instances', arguments: {} } });
	const instResp = await nextJson();
	assert.equal(instResp.id, 6);
	assert.equal(instResp.result.isError, false);
	const instData = JSON.parse(instResp.result.content[0].text);
	assert.deepEqual(instData.servers, []);
	assert.deepEqual(instData.clients, []);

	// 8. Tool runtime error returns isError: true
	send({ jsonrpc: '2.0', id: 7, method: 'tools/call', params: { name: 'qa_state', arguments: { clientId: 'missing' } } });
	const missingResp = await nextJson();
	assert.equal(missingResp.id, 7);
	assert.equal(missingResp.result.isError, true);
	assert.match(missingResp.result.content[0].text, /Unknown QA client/);

	// 9. Closing stdin exits cleanly
	child.stdin.end();
	const exitCode = await new Promise((resolve, reject) => {
		const timer = setTimeout(() => reject(new Error('MCP server did not exit on stdin close')), 5000);
		child.once('exit', code => {
			clearTimeout(timer);
			resolve(code);
		});
	});
	assert.equal(exitCode, 0);
	console.log('PASS: MCP JSON-RPC 2.0 stdio protocol & error handling');
}

async function testMockBridgeAndScreenshotIncludeImage() {
	const port = await findFreePort();
	const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'sector0-qa-test-'));
	const shotPath = path.join(tmpDir, 'mock.png');
	const tinyPng = Buffer.from('89504e470d0a1a0a0000000d49484452', 'hex');

	const received = [];
	const mockBridge = http.createServer(async (req, res) => {
		const chunks = [];
		for await (const c of req) chunks.push(c);
		const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString('utf8')) : null;
		received.push({ method: req.method, url: req.url, body });

		const send = obj => {
			const buf = Buffer.from(JSON.stringify(obj), 'utf8');
			res.writeHead(200, { 'Content-Type': 'application/json', 'Content-Length': buf.length });
			res.end(buf);
		};

		if (req.url === '/state') {
			send({ ready: true, inWorld: true, perf: { fps: 60 }, hud: { rects: [], overlaps: [] } });
		} else if (req.url === '/screenshot') {
			fs.writeFileSync(body.path, tinyPng);
			send({ ok: true, path: body.path, width: 854, height: 480, bytes: tinyPng.length, frameIndex: 42 });
		} else {
			send({ ok: true });
		}
	});

	await new Promise(resolve => mockBridge.listen(port, '127.0.0.1', resolve));
	try {
		const manager = createSessionManager('unit-test');
		const stateResp = await handleJsonRpcMessage(
			{ jsonrpc: '2.0', id: 10, method: 'tools/call', params: { name: 'qa_state', arguments: { qaPort: port } } },
			manager
		);
		assert.equal(stateResp.result.isError, false);
		assert.equal(JSON.parse(stateResp.result.content[0].text).perf.fps, 60);

		const ctrlResp = await handleJsonRpcMessage(
			{
				jsonrpc: '2.0',
				id: 11,
				method: 'tools/call',
				params: { name: 'qa_control', arguments: { qaPort: port, forward: true, holdMs: 1200, opticsToggle: true } },
			},
			manager
		);
		assert.equal(ctrlResp.result.isError, false);
		assert.deepEqual(received.at(-1).body, { forward: true, holdMs: 1200, opticsToggle: true });

		const shotResp = await handleJsonRpcMessage(
			{
				jsonrpc: '2.0',
				id: 12,
				method: 'tools/call',
				params: { name: 'qa_screenshot', arguments: { qaPort: port, path: shotPath, includeImage: true } },
			},
			manager
		);
		assert.equal(shotResp.result.isError, false);
		assert.equal(shotResp.result.content.length, 2);
		assert.equal(shotResp.result.content[1].type, 'image');
		assert.equal(shotResp.result.content[1].mimeType, 'image/png');
		assert.equal(shotResp.result.content[1].data, tinyPng.toString('base64'));
	} finally {
		mockBridge.close();
		fs.rmSync(tmpDir, { recursive: true, force: true });
	}
	console.log('PASS: bridge routing & screenshot image block');
}

async function testCliMode() {
	const child = spawn(process.execPath, [SERVER_PATH, '--cli', 'qa_list_instances', '{}'], {
		stdio: ['ignore', 'pipe', 'pipe'],
		windowsHide: true,
	});
	const out = [];
	const err = [];
	child.stdout.on('data', d => out.push(d));
	child.stderr.on('data', d => err.push(d));
	const code = await new Promise(resolve => child.once('exit', resolve));
	assert.equal(code, 0, `CLI exited ${code}: ${Buffer.concat(err).toString('utf8')}`);
	const parsed = JSON.parse(Buffer.concat(out).toString('utf8'));
	assert.ok(Array.isArray(parsed.servers));
	assert.ok(Array.isArray(parsed.clients));
	console.log('PASS: direct CLI mode');
}

async function testProcessCleanupHygiene() {
	const manager = createSessionManager('cleanup-test');
	const dummy = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], {
		stdio: 'ignore',
		windowsHide: true,
	});
	assert.ok(dummy.pid && isAlive(dummy.pid), 'dummy child should be alive');
	manager.trackPidForTest(dummy.pid);
	assert.equal(manager.trackedPidCount(), 1);

	const exited = new Promise(resolve => dummy.once('exit', () => resolve(true)));
	manager.cleanupAllSync();
	await Promise.race([
		exited,
		new Promise((_, reject) => setTimeout(() => reject(new Error('dummy process survived cleanupAllSync')), 4000)),
	]);
	assert.equal(manager.trackedPidCount(), 0);
	assert.equal(isAlive(dummy.pid), false);
	// Safe no-op on already dead pid
	killProcessTreeSync(dummy.pid);
	console.log('PASS: process tree cleanup hygiene');
}

assert.equal(TOOLS.length, EXPECTED_TOOLS.length);
await testOfflineUuid();
await testStdioMcpProtocol();
await testMockBridgeAndScreenshotIncludeImage();
await testCliMode();
await testProcessCleanupHygiene();
console.log('ALL QA MCP PROTOCOL TESTS PASSED');
