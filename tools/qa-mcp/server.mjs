#!/usr/bin/env node
/**
 * Sector-0 Local QA MCP Server (zero external dependencies, Node 22 built-ins only).
 *
 * Modes:
 *   1. MCP stdio (default):  node tools/qa-mcp/server.mjs
 *   2. Loopback HTTP broker: node tools/qa-mcp/server.mjs --serve [port]
 *   3. Direct CLI:           node tools/qa-mcp/server.mjs --cli <toolName> ['<jsonArgs>']
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import readline from 'node:readline';
import { spawn, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

export const REPO_ROOT = path.resolve(__dirname, '..', '..');
export const CLIENT_DIR = path.join(REPO_ROOT, 'client');
export const LAUNCH_CFG_PATH = path.join(CLIENT_DIR, '.gradle', 'loom-cache', 'launch.cfg');
export const ARG_FILE_PATH = path.join(CLIENT_DIR, 'build', 'loom-cache', 'argFiles', 'runClient');
export const DEFAULT_SERVER_BIN = path.join(REPO_ROOT, 'target', 'debug', 'sector0_server.exe');
export const ASSETS_DIR = path.join(REPO_ROOT, 'assets');
export const QA_RUNS_ROOT = path.join(REPO_ROOT, '.qa-runs');
export const QA_ARTIFACTS_ROOT = path.join(REPO_ROOT, '.qa-artifacts');
export const BROKER_STATE_FILE = path.join(QA_RUNS_ROOT, '.broker.json');

export const DEFAULT_OP_NAMES = [
	'QaBot1', 'QaBot2', 'QaBot3', 'QaBot4',
	'QaBot5', 'QaBot6', 'QaBot7', 'QaBot8',
	'Player375',
];

const PROTOCOL_VERSION = '2024-11-05';
const SAFE_ID_RE = /^[A-Za-z0-9._-]{1,64}$/;

/**
 * Exact Minecraft offline v3 UUID: UUID.nameUUIDFromBytes("OfflinePlayer:" + name).
 */
export function offlinePlayerUuid(name) {
	if (typeof name !== 'string' || name.length === 0) {
		throw new Error('username must be a non-empty string');
	}
	const hash = crypto.createHash('md5').update(`OfflinePlayer:${name}`, 'utf8').digest();
	hash[6] = (hash[6] & 0x0f) | 0x30;
	hash[8] = (hash[8] & 0x3f) | 0x80;
	const hex = hash.toString('hex');
	return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

export function sanitizeId(raw, fallback) {
	const value = raw == null || raw === '' ? fallback : String(raw);
	if (!SAFE_ID_RE.test(value)) {
		throw new Error(`Invalid identifier "${value}": must match ${SAFE_ID_RE}`);
	}
	return value;
}

export function findFreePort() {
	return new Promise((resolve, reject) => {
		const srv = net.createServer();
		srv.unref();
		srv.on('error', reject);
		srv.listen(0, '127.0.0.1', () => {
			const addr = srv.address();
			const port = typeof addr === 'object' && addr ? addr.port : 0;
			srv.close(err => (err ? reject(err) : resolve(port)));
		});
	});
}

export function killProcessTreeSync(pid) {
	if (!Number.isInteger(pid) || pid <= 0) {
		return;
	}
	try {
		if (process.platform === 'win32') {
			spawnSync('taskkill', ['/PID', String(pid), '/T', '/F'], {
				stdio: 'ignore',
				windowsHide: true,
			});
		} else {
			try {
				process.kill(-pid, 'SIGKILL');
			} catch {
				process.kill(pid, 'SIGKILL');
			}
		}
	} catch {
		// Process already exited.
	}
}

function isPidAlive(pid) {
	if (!Number.isInteger(pid) || pid <= 0) {
		return false;
	}
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
}

function sleep(ms) {
	return new Promise(resolve => setTimeout(resolve, ms));
}

function waitForTcpPort(port, timeoutMs, isDead) {
	const deadline = Date.now() + timeoutMs;
	return new Promise((resolve, reject) => {
		const attempt = () => {
			if (isDead()) {
				reject(new Error('Process exited before port became ready'));
				return;
			}
			const sock = net.connect({ host: '127.0.0.1', port });
			let settled = false;
			sock.setTimeout(500);
			sock.once('connect', () => {
				settled = true;
				sock.destroy();
				resolve();
			});
			const retry = () => {
				if (settled) return;
				settled = true;
				sock.destroy();
				if (Date.now() >= deadline) {
					reject(new Error(`Timed out after ${timeoutMs}ms waiting for 127.0.0.1:${port}`));
				} else {
					setTimeout(attempt, 150);
				}
			};
			sock.once('error', retry);
			sock.once('timeout', retry);
		};
		attempt();
	});
}

function httpJson(method, port, urlPath, bodyObj, timeoutMs = 15_000) {
	return new Promise((resolve, reject) => {
		const payload = bodyObj == null ? null : Buffer.from(JSON.stringify(bodyObj), 'utf8');
		const req = http.request(
			{
				hostname: '127.0.0.1',
				port,
				path: urlPath,
				method,
				timeout: timeoutMs,
				headers: payload
					? { 'Content-Type': 'application/json', 'Content-Length': payload.length }
					: undefined,
			},
			res => {
				const chunks = [];
				res.on('data', c => chunks.push(c));
				res.on('end', () => {
					const text = Buffer.concat(chunks).toString('utf8');
					let data;
					try {
						data = text.length > 0 ? JSON.parse(text) : {};
					} catch {
						data = { raw: text };
					}
					if (res.statusCode >= 200 && res.statusCode < 300) {
						resolve(data);
					} else {
						const msg = data?.error || `HTTP ${res.statusCode}: ${text.slice(0, 200)}`;
						reject(new Error(msg));
					}
				});
			}
		);
		req.on('timeout', () => req.destroy(new Error(`Request ${method} ${urlPath} timed out after ${timeoutMs}ms`)));
		req.on('error', reject);
		if (payload) {
			req.write(payload);
		}
		req.end();
	});
}

function defaultJavaExecutable() {
	if (process.env.JAVA_HOME) {
		const bin = path.join(process.env.JAVA_HOME, 'bin', process.platform === 'win32' ? 'java.exe' : 'java');
		if (fs.existsSync(bin)) {
			return bin;
		}
	}
	return process.platform === 'win32' ? 'java.exe' : 'java';
}

function attachLogSink(child, logPath, onLine) {
	const tail = [];
	const stream = fs.createWriteStream(logPath, { flags: 'a' });
	const pushLines = chunk => {
		stream.write(chunk);
		for (const line of chunk.toString('utf8').split(/\r?\n/)) {
			if (line.length === 0) continue;
			tail.push(line);
			if (tail.length > 100) {
				tail.shift();
			}
			if (onLine) {
				onLine(line);
			}
		}
	};
	child.stdout?.on('data', pushLines);
	child.stderr?.on('data', pushLines);
	child.once('close', () => stream.end());
	return tail;
}

function buildOptionsTxt() {
	return [
		'onboardAccessibility:false',
		'pauseOnLostFocus:false',
		'inactivityFpsLimit:"minimized"',
		'tutorialStep:none',
		'soundCategory_master:0.0',
		'maxFps:60',
		'fullscreen:false',
		'',
	].join('\n');
}

function ensureAssetsLink(workdir) {
	const dst = path.join(workdir, 'assets');
	try {
		const stat = fs.lstatSync(dst);
		if (stat.isSymbolicLink() || stat.isDirectory()) {
			return;
		}
	} catch {
		// Does not exist yet.
	}
	if (fs.existsSync(ASSETS_DIR)) {
		fs.symlinkSync(ASSETS_DIR, dst, process.platform === 'win32' ? 'junction' : 'dir');
	}
}

export const TOOLS = [
	{
		name: 'qa_start_server',
		description: 'Start an isolated Sector-0 server with pre-seeded level-4 ops.json and linked assets.',
		inputSchema: {
			type: 'object',
			properties: {
				serverId: { type: 'string', description: 'Unique server identifier (default: server-1)' },
				port: { type: 'integer', minimum: 1, maximum: 65535, description: 'TCP port (ephemeral if omitted)' },
				session: { type: 'string', description: 'QA session folder name' },
				preset: { type: 'string', description: 'World preset (default: flat)' },
				binaryPath: { type: 'string', description: 'Override path to sector0_server.exe' },
				extraOps: { type: 'array', items: { type: 'string' }, description: 'Additional OP usernames' },
				env: { type: 'object', additionalProperties: { type: 'string' }, description: 'Extra env vars' },
				waitReadyMs: { type: 'integer', description: 'Ready timeout in ms (default: 30000)' },
			},
		},
	},
	{
		name: 'qa_stop_server',
		description: 'Stop a tracked QA server process tree cleanly.',
		inputSchema: {
			type: 'object',
			properties: {
				serverId: { type: 'string', description: 'Server ID (defaults to sole server if omitted)' },
				all: { type: 'boolean', description: 'Stop all running QA servers' },
			},
		},
	},
	{
		name: 'qa_spawn_client',
		description: 'Spawn an isolated GPU Minecraft 26.4 Fabric client with QA HTTP bridge enabled.',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string', description: 'Unique client identifier (default: client-N)' },
				username: { type: 'string', description: 'Offline username (default: QaBotN)' },
				session: { type: 'string', description: 'QA session folder name' },
				qaPort: { type: 'integer', minimum: 1, maximum: 65535, description: 'QA bridge loopback port' },
				connectHost: { type: 'string', description: 'Server host to connect to (default: 127.0.0.1)' },
				connectPort: { type: 'integer', minimum: 1, maximum: 65535, description: 'Auto-connect server port' },
				connectMode: { type: 'string', enum: ['quickplay', 'bridge'], description: 'Auto-connect mechanism' },
				width: { type: 'integer', description: 'Window width in pixels (default: 854)' },
				height: { type: 'integer', description: 'Window height in pixels (default: 480)' },
				waitReadyMs: { type: 'integer', description: 'Bridge ready timeout in ms (default: 60000)' },
				waitInWorldMs: { type: 'integer', description: 'In-world timeout when auto-connecting (default: 25000)' },
				javaPath: { type: 'string', description: 'Override java.exe executable path' },
				extraJvmArgs: { type: 'array', items: { type: 'string' }, description: 'Additional JVM flags' },
			},
		},
	},
	{
		name: 'qa_stop_client',
		description: 'Disconnect and stop a tracked QA Minecraft client process tree.',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string', description: 'Client ID (defaults to sole client if omitted)' },
				all: { type: 'boolean', description: 'Stop all running QA clients' },
			},
		},
	},
	{
		name: 'qa_list_instances',
		description: 'List active QA servers and clients with live status and ports.',
		inputSchema: { type: 'object', properties: {} },
	},
	{
		name: 'qa_connect',
		description: 'Connect a QA client to a Minecraft server and optionally wait until in-world.',
		inputSchema: {
			type: 'object',
			required: ['port'],
			properties: {
				clientId: { type: 'string' },
				qaPort: { type: 'integer' },
				host: { type: 'string', description: 'Server host (default: 127.0.0.1)' },
				port: { type: 'integer', minimum: 1, maximum: 65535, description: 'Server TCP port' },
				waitInWorldMs: { type: 'integer', description: 'Wait up to ms for inWorld (default: 20000, 0 to skip)' },
			},
		},
	},
	{
		name: 'qa_command',
		description: 'Send a slash command or chat message from a QA client.',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string' },
				qaPort: { type: 'integer' },
				command: { type: 'string', description: 'Slash command (leading / optional)' },
				chat: { type: 'string', description: 'Plain chat message' },
			},
		},
	},
	{
		name: 'qa_control',
		description: 'Inject held movement/vehicle controls (TTL auto-release) and one-shot action/UI pulses.',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string' },
				qaPort: { type: 'integer' },
				holdMs: { type: 'integer', minimum: 0, maximum: 10000 },
				throttle: { type: 'number', minimum: -1, maximum: 1 },
				steer: { type: 'number', minimum: -1, maximum: 1 },
				brake: { type: 'boolean' },
				forward: { type: 'boolean' },
				backward: { type: 'boolean' },
				left: { type: 'boolean' },
				right: { type: 'boolean' },
				jump: { type: 'boolean' },
				sprint: { type: 'boolean' },
				sneak: { type: 'boolean' },
				firePrimary: { type: 'boolean' },
				fireSecondary: { type: 'boolean' },
				enterExit: { type: 'boolean' },
				shiftHeld: { type: 'boolean' },
				seatNext: { type: 'boolean' },
				seatPrev: { type: 'boolean' },
				opticsToggle: { type: 'boolean' },
				zoomCycle: { type: 'boolean' },
				sensorToggle: { type: 'boolean' },
				lrfPing: { type: 'boolean' },
				smoke: { type: 'boolean' },
				fpe: { type: 'boolean' },
				headlights: { type: 'boolean' },
				stabilizer: { type: 'boolean' },
				ammoSlot: { type: 'integer', minimum: 0, maximum: 2 },
				togglePerspective: { type: 'boolean' },
				openPauseScreen: { type: 'boolean' },
				closeScreen: { type: 'boolean' },
				clear: { type: 'boolean' },
			},
		},
	},
	{
		name: 'qa_look',
		description: 'Deterministically set a QA client look yaw/pitch, or aim at world coordinates or a vehicle ID.',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string' },
				qaPort: { type: 'integer' },
				yaw: { type: 'number' },
				pitch: { type: 'number' },
				aimWorld: { type: 'array', items: { type: 'number' }, minItems: 3, maxItems: 3 },
				aimVehicleId: { type: 'integer' },
				aimOffsetY: { type: 'number' },
			},
		},
	},
	{
		name: 'qa_state',
		description: 'Fetch full JSON telemetry snapshot (player, seat, optics, vehicles, camera, clipping, perf, hud, chat).',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string' },
				qaPort: { type: 'integer' },
			},
		},
	},
	{
		name: 'qa_wait',
		description: 'Wait for N client ticks and/or rendered frames.',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string' },
				qaPort: { type: 'integer' },
				ticks: { type: 'integer', minimum: 0, maximum: 1200 },
				frames: { type: 'integer', minimum: 0, maximum: 1200 },
				timeoutMs: { type: 'integer', minimum: 100, maximum: 60000 },
			},
		},
	},
	{
		name: 'qa_screenshot',
		description: 'Capture a live GPU framebuffer PNG screenshot from a QA client.',
		inputSchema: {
			type: 'object',
			properties: {
				clientId: { type: 'string' },
				qaPort: { type: 'integer' },
				path: { type: 'string', description: 'Custom output PNG path' },
				name: { type: 'string', description: 'Short label for artifact filename' },
				downscale: { type: 'integer', enum: [1, 2], description: '1 (native) or 2 (half-res)' },
				waitFrames: { type: 'integer', minimum: 0, maximum: 60 },
				includeImage: { type: 'boolean', description: 'Return inline base64 PNG image block in MCP reply' },
			},
		},
	},
];

const TOOL_SET = new Set(TOOLS.map(t => t.name));

export function createSessionManager(defaultSession) {
	const sessionName = sanitizeId(
		defaultSession,
		`qa-${new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19)}`
	);
	const servers = new Map();
	const clients = new Map();
	const trackedPids = new Set();
	let serverSeq = 0;
	let clientSeq = 0;

	function resolveClientPort(args = {}) {
		if (Number.isInteger(args.qaPort) && args.qaPort >= 1 && args.qaPort <= 65535) {
			return { qaPort: args.qaPort, clientId: args.clientId || `port-${args.qaPort}` };
		}
		let id = args.clientId;
		if (!id) {
			if (clients.size === 1) {
				id = clients.keys().next().value;
			} else if (clients.size === 0) {
				throw new Error('No QA clients running; spawn one with qa_spawn_client or pass qaPort');
			} else {
				throw new Error(`Multiple QA clients running (${[...clients.keys()].join(', ')}); specify clientId`);
			}
		}
		const rec = clients.get(id);
		if (!rec) {
			throw new Error(`Unknown QA client "${id}"`);
		}
		return { qaPort: rec.qaPort, clientId: id, record: rec };
	}

	async function waitUntilInWorld(qaPort, timeoutMs, isDead) {
		const deadline = Date.now() + timeoutMs;
		let lastHealth = null;
		while (Date.now() < deadline) {
			if (isDead && isDead()) {
				throw new Error('Client process exited while connecting to server');
			}
			try {
				const h = await httpJson('GET', qaPort, '/health', null, 3000);
				lastHealth = h;
				if (h.inWorld) {
					return h;
				}
				if (h.screen === 'DisconnectedScreen') {
					throw new Error('Client reached DisconnectedScreen while connecting');
				}
			} catch (err) {
				if (err.message.includes('DisconnectedScreen')) {
					throw err;
				}
			}
			await sleep(250);
		}
		throw new Error(`Timed out after ${timeoutMs}ms waiting for inWorld (last health: ${JSON.stringify(lastHealth)})`);
	}

	async function startServer(args = {}) {
		const serverId = sanitizeId(args.serverId, `server-${++serverSeq}`);
		if (servers.has(serverId)) {
			throw new Error(`Server "${serverId}" is already running`);
		}
		const session = sanitizeId(args.session, sessionName);
		const bin = args.binaryPath ? path.resolve(args.binaryPath) : DEFAULT_SERVER_BIN;
		if (!fs.existsSync(bin)) {
			throw new Error(`Server binary not found: ${bin}`);
		}
		const port = args.port != null ? Number(args.port) : await findFreePort();
		if (!Number.isInteger(port) || port < 1 || port > 65535) {
			throw new Error(`Invalid port: ${args.port}`);
		}

		const workdir = path.join(QA_RUNS_ROOT, session, `server-${serverId}`);
		fs.mkdirSync(workdir, { recursive: true });
		ensureAssetsLink(workdir);

		const opNames = [...new Set([...DEFAULT_OP_NAMES, ...(Array.isArray(args.extraOps) ? args.extraOps : [])])];
		const opsJson = opNames.map(name => ({
			uuid: offlinePlayerUuid(name),
			name,
			level: 4,
			bypassesPlayerLimit: false,
		}));
		fs.writeFileSync(path.join(workdir, 'ops.json'), JSON.stringify(opsJson, null, 2), 'utf8');

		const logPath = path.join(workdir, 'server.log');
		const env = {
			...process.env,
			MCRS_PORT: String(port),
			MCRS_LAN_ANNOUNCE: 'false',
			MCRS_WORLD_PRESET: args.preset || 'flat',
			...(args.env && typeof args.env === 'object' ? args.env : {}),
		};

		const child = spawn(bin, [], {
			cwd: workdir,
			env,
			stdio: ['ignore', 'pipe', 'pipe'],
			windowsHide: true,
		});
		const pid = child.pid;
		if (!pid) {
			throw new Error(`Failed to spawn server binary: ${bin}`);
		}
		trackedPids.add(pid);
		let exited = false;
		let exitCode = null;
		let worldReadyLogged = false;
		let scheduleReadyLogged = false;
		const WORLD_READY_RE = /All dimensions enqueued|Listening|Proving Ground|\bready\b/i;
		const SCHEDULE_READY_RE = /FixedUpdate schedule built|Listening|Proving Ground/i;
		const logTail = attachLogSink(child, logPath, line => {
			if (!worldReadyLogged && WORLD_READY_RE.test(line)) {
				worldReadyLogged = true;
			}
			if (!scheduleReadyLogged && SCHEDULE_READY_RE.test(line)) {
				scheduleReadyLogged = true;
			}
		});
		child.once('exit', code => {
			exited = true;
			exitCode = code;
			trackedPids.delete(pid);
			servers.delete(serverId);
		});

		const rec = {
			serverId,
			session,
			pid,
			port,
			workdir,
			logPath,
			child,
			logTail,
			startedAt: Date.now(),
		};
		servers.set(serverId, rec);

		const waitMs = Number.isFinite(args.waitReadyMs) ? Math.max(500, args.waitReadyMs) : 60_000;
		const deadline = Date.now() + waitMs;
		try {
			await waitForTcpPort(port, waitMs, () => exited);
			// Wait for Cranelift JIT + worldgen initialization to finish so clients never connect mid-boot.
			while (!worldReadyLogged && Date.now() < deadline) {
				if (exited) {
					throw new Error('Process exited while initializing worldgen/dimensions');
				}
				await sleep(150);
			}
			if (worldReadyLogged && !scheduleReadyLogged) {
				const settleUntil = Math.min(deadline, Date.now() + 6500);
				while (!scheduleReadyLogged && Date.now() < settleUntil) {
					if (exited) {
						throw new Error('Process exited while building server tick schedules');
					}
					await sleep(150);
				}
			}
		} catch (err) {
			killProcessTreeSync(pid);
			trackedPids.delete(pid);
			servers.delete(serverId);
			throw new Error(
				`${err.message} (exitCode=${exitCode}). Last log lines:\n${logTail.slice(-20).join('\n')}`
			);
		}

		return {
			serverId,
			pid,
			host: '127.0.0.1',
			port,
			workdir,
			logPath,
			ops: opNames,
		};
	}

	async function stopServer(args = {}) {
		const targets = [];
		if (args.all) {
			targets.push(...servers.keys());
		} else if (args.serverId) {
			if (!servers.has(args.serverId)) {
				return { ok: true, stopped: [] };
			}
			targets.push(args.serverId);
		} else if (servers.size === 1) {
			targets.push(servers.keys().next().value);
		} else if (servers.size > 1) {
			throw new Error(`Multiple servers running (${[...servers.keys()].join(', ')}); pass serverId or all:true`);
		}

		const stopped = [];
		for (const id of targets) {
			const rec = servers.get(id);
			if (!rec) continue;
			killProcessTreeSync(rec.pid);
			trackedPids.delete(rec.pid);
			servers.delete(id);
			stopped.push({ serverId: id, pid: rec.pid, port: rec.port });
		}
		return { ok: true, stopped };
	}

	async function spawnClient(args = {}) {
		const idx = ++clientSeq;
		const clientId = sanitizeId(args.clientId, `client-${idx}`);
		if (clients.has(clientId)) {
			throw new Error(`Client "${clientId}" is already running`);
		}
		if (!fs.existsSync(LAUNCH_CFG_PATH)) {
			throw new Error(`Missing Loom launch.cfg: ${LAUNCH_CFG_PATH}`);
		}
		if (!fs.existsSync(ARG_FILE_PATH)) {
			throw new Error(`Missing Loom argFile: ${ARG_FILE_PATH} (run gradlew.bat test/classes first)`);
		}

		const session = sanitizeId(args.session, sessionName);
		const username = sanitizeId(args.username, `QaBot${idx}`);
		const uuid = offlinePlayerUuid(username);
		const qaPort = args.qaPort != null ? Number(args.qaPort) : await findFreePort();
		if (!Number.isInteger(qaPort) || qaPort < 1 || qaPort > 65535) {
			throw new Error(`Invalid qaPort: ${args.qaPort}`);
		}

		const gameDir = path.join(QA_RUNS_ROOT, session, clientId);
		fs.mkdirSync(gameDir, { recursive: true });
		fs.writeFileSync(path.join(gameDir, 'options.txt'), buildOptionsTxt(), 'utf8');

		const width = Number.isInteger(args.width) && args.width >= 320 ? args.width : 854;
		const height = Number.isInteger(args.height) && args.height >= 240 ? args.height : 480;
		const connectHost = args.connectHost || '127.0.0.1';
		const connectPort = args.connectPort != null ? Number(args.connectPort) : null;
		const connectMode = args.connectMode || 'quickplay';

		const jvmArgs = [
			'-Xmx2G',
			`-Dfabric.dli.config=${LAUNCH_CFG_PATH}`,
			'-Dfabric.dli.env=client',
			'-Dfabric.dli.main=net.fabricmc.loader.impl.launch.knot.KnotClient',
			`-Dsector0.qa.port=${qaPort}`,
			...(Array.isArray(args.extraJvmArgs) ? args.extraJvmArgs.map(String) : []),
			`@${ARG_FILE_PATH}`,
			'net.fabricmc.devlaunchinjector.Main',
			'--gameDir', gameDir,
			'--username', username,
			'--uuid', uuid,
			'--accessToken', '0',
			'--version', '26.4-snapshot-7',
			'--versionType', 'sector0-qa',
			'--width', String(width),
			'--height', String(height),
		];
		if (connectPort && connectMode !== 'bridge') {
			jvmArgs.push('--quickPlayMultiplayer', `${connectHost}:${connectPort}`);
		}

		const javaBin = args.javaPath ? path.resolve(args.javaPath) : defaultJavaExecutable();
		const logPath = path.join(gameDir, 'client.log');
		const child = spawn(javaBin, jvmArgs, {
			cwd: gameDir,
			env: process.env,
			stdio: ['ignore', 'pipe', 'pipe'],
			windowsHide: true,
		});
		const pid = child.pid;
		if (!pid) {
			throw new Error(`Failed to spawn java client: ${javaBin}`);
		}
		trackedPids.add(pid);
		let exited = false;
		let exitCode = null;
		const logTail = attachLogSink(child, logPath);
		child.once('exit', code => {
			exited = true;
			exitCode = code;
			trackedPids.delete(pid);
			clients.delete(clientId);
		});

		const rec = {
			clientId,
			session,
			pid,
			username,
			uuid,
			qaPort,
			gameDir,
			logPath,
			child,
			logTail,
			startedAt: Date.now(),
		};
		clients.set(clientId, rec);

		const waitReadyMs = Number.isFinite(args.waitReadyMs) ? Math.max(2000, args.waitReadyMs) : 60_000;
		const readyDeadline = Date.now() + waitReadyMs;
		let health = null;
		while (Date.now() < readyDeadline) {
			if (exited) {
				throw new Error(
					`Client "${clientId}" exited early (code=${exitCode}). Last log lines:\n${logTail.slice(-25).join('\n')}`
				);
			}
			try {
				const h = await httpJson('GET', qaPort, '/health', null, 2000);
				health = h;
				if (h.ready) {
					break;
				}
			} catch {
				// Bridge still booting.
			}
			await sleep(300);
		}
		if (!health?.ready) {
			killProcessTreeSync(pid);
			trackedPids.delete(pid);
			clients.delete(clientId);
			throw new Error(
				`Timed out waiting ${waitReadyMs}ms for client "${clientId}" QA bridge on 127.0.0.1:${qaPort}. Last logs:\n${logTail.slice(-25).join('\n')}`
			);
		}

		if (connectPort) {
			if (connectMode === 'bridge') {
				await httpJson('POST', qaPort, '/connect', { host: connectHost, port: connectPort }, 5000);
			}
			const waitInWorldMs = Number.isFinite(args.waitInWorldMs) ? args.waitInWorldMs : 25_000;
			if (waitInWorldMs > 0) {
				health = await waitUntilInWorld(qaPort, waitInWorldMs, () => exited);
			}
		}

		return {
			clientId,
			pid,
			username,
			uuid,
			qaPort,
			gameDir,
			logPath,
			health,
		};
	}

	async function stopClient(args = {}) {
		const targets = [];
		if (args.all) {
			targets.push(...clients.keys());
		} else if (args.clientId) {
			if (!clients.has(args.clientId)) {
				return { ok: true, stopped: [] };
			}
			targets.push(args.clientId);
		} else if (clients.size === 1) {
			targets.push(clients.keys().next().value);
		} else if (clients.size > 1) {
			throw new Error(`Multiple clients running (${[...clients.keys()].join(', ')}); pass clientId or all:true`);
		}

		const stopped = [];
		for (const id of targets) {
			const rec = clients.get(id);
			if (!rec) continue;
			try {
				await httpJson('POST', rec.qaPort, '/disconnect', {}, 1000);
			} catch {
				// Best-effort disconnect before forced tree kill.
			}
			killProcessTreeSync(rec.pid);
			trackedPids.delete(rec.pid);
			clients.delete(id);
			stopped.push({ clientId: id, pid: rec.pid, qaPort: rec.qaPort });
		}
		return { ok: true, stopped };
	}

	async function listInstances() {
		const srvList = [...servers.values()].map(s => ({
			serverId: s.serverId,
			pid: s.pid,
			alive: isPidAlive(s.pid),
			host: '127.0.0.1',
			port: s.port,
			workdir: s.workdir,
			logPath: s.logPath,
		}));
		const cliList = [];
		for (const c of clients.values()) {
			let health = null;
			try {
				health = await httpJson('GET', c.qaPort, '/health', null, 1500);
			} catch {
				health = null;
			}
			cliList.push({
				clientId: c.clientId,
				pid: c.pid,
				alive: isPidAlive(c.pid),
				username: c.username,
				uuid: c.uuid,
				qaPort: c.qaPort,
				gameDir: c.gameDir,
				logPath: c.logPath,
				health,
			});
		}
		return { session: sessionName, servers: srvList, clients: cliList };
	}

	async function callTool(name, args = {}) {
		if (!TOOL_SET.has(name)) {
			const err = new Error(`Unknown tool: ${name}`);
			err.code = -32602;
			throw err;
		}
		switch (name) {
			case 'qa_start_server':
				return { data: await startServer(args) };
			case 'qa_stop_server':
				return { data: await stopServer(args) };
			case 'qa_spawn_client':
				return { data: await spawnClient(args) };
			case 'qa_stop_client':
				return { data: await stopClient(args) };
			case 'qa_list_instances':
				return { data: await listInstances() };
			case 'qa_connect': {
				const { qaPort, record } = resolveClientPort(args);
				const host = args.host || '127.0.0.1';
				const port = Number(args.port);
				if (!Number.isInteger(port) || port < 1 || port > 65535) {
					throw new Error('port must be an integer in 1..65535');
				}
				const res = await httpJson('POST', qaPort, '/connect', { host, port }, 5000);
				const waitMs = args.waitInWorldMs !== undefined ? Number(args.waitInWorldMs) : 20_000;
				let health = null;
				if (waitMs > 0) {
					health = await waitUntilInWorld(qaPort, waitMs, record ? () => !isPidAlive(record.pid) : null);
				}
				return { data: { ...res, health } };
			}
			case 'qa_command': {
				const { qaPort } = resolveClientPort(args);
				return { data: await httpJson('POST', qaPort, '/command', { command: args.command, chat: args.chat }, 5000) };
			}
			case 'qa_control': {
				const { qaPort } = resolveClientPort(args);
				const payload = { ...args };
				delete payload.clientId;
				delete payload.qaPort;
				return { data: await httpJson('POST', qaPort, '/control', payload, 5000) };
			}
			case 'qa_look': {
				const { qaPort } = resolveClientPort(args);
				const payload = { ...args };
				delete payload.clientId;
				delete payload.qaPort;
				return { data: await httpJson('POST', qaPort, '/look', payload, 5000) };
			}
			case 'qa_state': {
				const { qaPort } = resolveClientPort(args);
				return { data: await httpJson('GET', qaPort, '/state', null, 5000) };
			}
			case 'qa_wait': {
				const { qaPort } = resolveClientPort(args);
				const timeoutMs = Number.isFinite(args.timeoutMs) ? args.timeoutMs : 15_000;
				return {
					data: await httpJson(
						'POST',
						qaPort,
						'/wait',
						{ ticks: args.ticks, frames: args.frames, timeoutMs },
						timeoutMs + 2000
					),
				};
			}
			case 'qa_screenshot': {
				const { qaPort, clientId, record } = resolveClientPort(args);
				const sess = record ? record.session : sessionName;
				let outPath;
				if (args.path) {
					outPath = path.resolve(args.path);
				} else {
					const label = args.name ? sanitizeId(args.name, 'shot') : String(Date.now());
					const dir = path.join(QA_ARTIFACTS_ROOT, sess);
					fs.mkdirSync(dir, { recursive: true });
					outPath = path.join(dir, `${sanitizeId(clientId, 'client')}-${label}.png`);
				}
				const data = await httpJson(
					'POST',
					qaPort,
					'/screenshot',
					{
						path: outPath,
						downscale: args.downscale ?? 1,
						waitFrames: args.waitFrames ?? 1,
					},
					20_000
				);
				let imageBase64 = null;
				if (args.includeImage && data.path && fs.existsSync(data.path)) {
					imageBase64 = fs.readFileSync(data.path).toString('base64');
				}
				return { data, imageBase64 };
			}
			default:
				throw new Error(`Unhandled tool: ${name}`);
		}
	}

	function cleanupAllSync() {
		for (const pid of [...trackedPids]) {
			killProcessTreeSync(pid);
			trackedPids.delete(pid);
		}
		servers.clear();
		clients.clear();
	}

	return {
		sessionName,
		callTool,
		cleanupAllSync,
		trackedPidCount: () => trackedPids.size,
		trackPidForTest: pid => trackedPids.add(pid),
	};
}

export async function handleJsonRpcMessage(msg, manager) {
	if (!msg || typeof msg !== 'object' || msg.jsonrpc !== '2.0' || typeof msg.method !== 'string') {
		return {
			jsonrpc: '2.0',
			id: msg?.id ?? null,
			error: { code: -32600, message: 'Invalid JSON-RPC 2.0 request' },
		};
	}

	const isNotification = msg.id === undefined;
	if (msg.method === 'notifications/initialized' || msg.method.startsWith('notifications/')) {
		return null;
	}

	const ok = result => (isNotification ? null : { jsonrpc: '2.0', id: msg.id, result });
	const fail = (code, message) => (isNotification ? null : { jsonrpc: '2.0', id: msg.id, error: { code, message } });

	switch (msg.method) {
		case 'initialize':
			return ok({
				protocolVersion: msg.params?.protocolVersion || PROTOCOL_VERSION,
				capabilities: { tools: {} },
				serverInfo: { name: 'sector0-qa', version: '1.0.0' },
			});
		case 'ping':
			return ok({});
		case 'tools/list':
			return ok({ tools: TOOLS });
		case 'tools/call': {
			const name = msg.params?.name;
			const args = msg.params?.arguments ?? {};
			if (typeof name !== 'string' || !TOOL_SET.has(name)) {
				return fail(-32602, `Unknown tool: ${String(name)}`);
			}
			if (typeof args !== 'object' || args === null || Array.isArray(args)) {
				return fail(-32602, 'Tool arguments must be a JSON object');
			}
			try {
				const { data, imageBase64 } = await manager.callTool(name, args);
				const content = [{ type: 'text', text: JSON.stringify(data, null, 2) }];
				if (imageBase64) {
					content.push({ type: 'image', data: imageBase64, mimeType: 'image/png' });
				}
				return ok({ content, isError: false });
			} catch (err) {
				return ok({
					content: [{ type: 'text', text: err?.message || String(err) }],
					isError: true,
				});
			}
		}
		default:
			return fail(-32601, `Method not found: ${msg.method}`);
	}
}

function installProcessHygiene(manager, extraCleanup) {
	let cleaned = false;
	const cleanup = () => {
		if (cleaned) return;
		cleaned = true;
		try {
			extraCleanup?.();
		} catch {
			// Ignore.
		}
		manager.cleanupAllSync();
	};
	process.on('exit', cleanup);
	for (const sig of ['SIGINT', 'SIGTERM']) {
		process.on(sig, () => {
			cleanup();
			process.exit(0);
		});
	}
	return cleanup;
}

function runMcpStdio(manager) {
	const cleanup = installProcessHygiene(manager);
	const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
	let chain = Promise.resolve();

	const writeMsg = obj => {
		if (obj != null) {
			process.stdout.write(`${JSON.stringify(obj)}\n`);
		}
	};

	rl.on('line', rawLine => {
		const line = rawLine.trim();
		if (!line) return;
		chain = chain.then(async () => {
			let parsed;
			try {
				parsed = JSON.parse(line);
			} catch (err) {
				writeMsg({
					jsonrpc: '2.0',
					id: null,
					error: { code: -32700, message: `Parse error: ${err.message}` },
				});
				return;
			}
			const response = await handleJsonRpcMessage(parsed, manager);
			writeMsg(response);
		});
	});

	rl.on('close', () => {
		chain.finally(() => {
			cleanup();
			process.exit(0);
		});
	});
}

async function runHttpBroker(manager, requestedPort) {
	const port = requestedPort ? Number(requestedPort) : await findFreePort();
	fs.mkdirSync(QA_RUNS_ROOT, { recursive: true });

	const cleanup = installProcessHygiene(manager, () => {
		try {
			if (fs.existsSync(BROKER_STATE_FILE)) {
				const cur = JSON.parse(fs.readFileSync(BROKER_STATE_FILE, 'utf8'));
				if (cur.pid === process.pid) {
					fs.unlinkSync(BROKER_STATE_FILE);
				}
			}
		} catch {
			// Ignore.
		}
	});

	const srv = http.createServer(async (req, res) => {
		const send = (status, obj) => {
			const buf = Buffer.from(JSON.stringify(obj), 'utf8');
			res.writeHead(status, { 'Content-Type': 'application/json', 'Content-Length': buf.length });
			res.end(buf);
		};
		try {
			if (req.method === 'GET' && req.url === '/health') {
				send(200, { ok: true, pid: process.pid, port, session: manager.sessionName });
				return;
			}
			if (req.method === 'POST' && req.url === '/shutdown') {
				send(200, { ok: true });
				setImmediate(() => {
					srv.close();
					cleanup();
					process.exit(0);
				});
				return;
			}
			if (req.method === 'POST' && req.url?.startsWith('/tool/')) {
				const toolName = decodeURIComponent(req.url.slice('/tool/'.length));
				const chunks = [];
				for await (const chunk of req) chunks.push(chunk);
				const raw = Buffer.concat(chunks).toString('utf8').trim();
				const args = raw ? JSON.parse(raw) : {};
				const { data } = await manager.callTool(toolName, args);
				send(200, { ok: true, result: data });
				return;
			}
			send(404, { ok: false, error: 'Not found' });
		} catch (err) {
			send(400, { ok: false, error: err?.message || String(err) });
		}
	});

	await new Promise((resolve, reject) => {
		srv.once('error', reject);
		srv.listen(port, '127.0.0.1', resolve);
	});
	fs.writeFileSync(BROKER_STATE_FILE, JSON.stringify({ port, pid: process.pid, session: manager.sessionName }), 'utf8');
	process.stdout.write(`${JSON.stringify({ ok: true, mode: 'broker', host: '127.0.0.1', port, pid: process.pid, session: manager.sessionName })}\n`);
}

async function resolveLiveBrokerPort(explicitPort) {
	const candidate = explicitPort
		|| (process.env.SECTOR0_QA_BROKER_PORT ? Number(process.env.SECTOR0_QA_BROKER_PORT) : null)
		|| (() => {
			try {
				return JSON.parse(fs.readFileSync(BROKER_STATE_FILE, 'utf8')).port;
			} catch {
				return null;
			}
		})();
	if (!Number.isInteger(candidate) || candidate < 1 || candidate > 65535) {
		return null;
	}
	try {
		const h = await httpJson('GET', candidate, '/health', null, 1000);
		return h?.ok ? candidate : null;
	} catch {
		return null;
	}
}

async function runCli(argv) {
	let brokerPortArg = null;
	const rest = [];
	for (let i = 0; i < argv.length; i++) {
		if (argv[i] === '--broker-port' && i + 1 < argv.length) {
			brokerPortArg = Number(argv[++i]);
		} else {
			rest.push(argv[i]);
		}
	}
	const toolName = rest[0];
	const rawArgs = rest[1] ?? '{}';
	if (!toolName) {
		throw new Error('Usage: node tools/qa-mcp/server.mjs --cli <toolName> [\'<jsonArgs>\']');
	}
	const args = JSON.parse(rawArgs);
	const brokerPort = await resolveLiveBrokerPort(brokerPortArg);

	if (toolName === 'qa_shutdown') {
		if (!brokerPort) {
			process.stdout.write(`${JSON.stringify({ ok: true, note: 'No broker running' })}\n`);
			return;
		}
		const res = await httpJson('POST', brokerPort, '/shutdown', {}, 5000);
		process.stdout.write(`${JSON.stringify(res, null, 2)}\n`);
		return;
	}

	if (brokerPort) {
		const resp = await httpJson('POST', brokerPort, `/tool/${encodeURIComponent(toolName)}`, args, 90_000);
		process.stdout.write(`${JSON.stringify(resp.result, null, 2)}\n`);
		return;
	}

	const manager = createSessionManager();
	try {
		const { data } = await manager.callTool(toolName, args);
		process.stdout.write(`${JSON.stringify(data, null, 2)}\n`);
	} finally {
		manager.cleanupAllSync();
	}
}

async function main() {
	const args = process.argv.slice(2);
	if (args[0] === '--serve') {
		const manager = createSessionManager();
		await runHttpBroker(manager, args[1]);
		return;
	}
	if (args[0] === '--cli') {
		await runCli(args.slice(1));
		return;
	}
	const manager = createSessionManager();
	runMcpStdio(manager);
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename);
if (isMain) {
	main().catch(err => {
		process.stderr.write(`${err?.stack || err}\n`);
		process.exit(1);
	});
}
