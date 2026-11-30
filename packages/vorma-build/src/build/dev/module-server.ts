import type { EventEmitter } from "node:events";
import {
	createServer,
	type IncomingMessage,
	type RequestListener,
	type ServerResponse,
} from "node:http";
import type { Duplex } from "node:stream";
import { Effect } from "effect";
import { MODULE_SERVER_HOST } from "../config/vite-options.js";
import { describeCause } from "../issues.js";
import {
	DEV_RECONNECT_PATHNAME,
	type DevUpdateOutcome,
} from "./browser-source.js";
import { createHeldConnections } from "./held-connections.js";
import {
	activateUpgradeListener,
	forgetUpgradeListener,
	registerUpgradeListener,
	type UpgradeListeners,
} from "./upgrade-listeners.js";

/** The module server could not listen on its port, which another process took. */
export type DevModuleServerIssue = {
	readonly _tag: "DevModuleServerIssue";
	readonly port: number;
	readonly msg: string;
	readonly cause: unknown;
};

/** Where Vorma's module server listens; development documents load browser modules from its origin. */
export type DevModuleServerAddress = {
	readonly port: number;
	/** `http://127.0.0.1:<port>`. */
	readonly origin: string;
	/** `ws://127.0.0.1:<port>`, which Vite's hot update connection uses. */
	readonly webSocketOrigin: string;
};

export function createDevModuleServerAddress(
	port: number,
): DevModuleServerAddress {
	return {
		port,
		origin: `http://${MODULE_SERVER_HOST}:${port}`,
		webSocketOrigin: `ws://${MODULE_SERVER_HOST}:${port}`,
	};
}

/** A listener of the HTTP server's `upgrade` event, as Vite's WebSocket server registers it. */
type UpgradeListener = (
	request: IncomingMessage,
	socket: Duplex,
	head: Buffer,
) => void;

/** A listener of an event of the HTTP server. */
type EventListener = Parameters<EventEmitter["on"]>[1];

/** A request that the module server holds during Vorma's restart of Vite. */
type HeldRequest = {
	readonly request: IncomingMessage;
	readonly response: ServerResponse;
};

/** A WebSocket upgrade that the module server holds while no Vite server is active. */
type HeldUpgrade = {
	readonly request: IncomingMessage;
	readonly socket: Duplex;
	readonly head: Buffer;
};

/**
 * The imports of the reconnect module (see `DEV_RECONNECT_PATHNAME`).
 * During startup, server work, a restart, or recovery from a failed update,
 * each import waits for the next update's outcome. After a successful update,
 * Vorma can return that outcome immediately.
 */
type ReconnectImports =
	| { readonly kind: "answering" }
	| {
			readonly kind: "waiting";
			readonly responses: ReturnType<
				typeof createHeldConnections<ServerResponse>
			>;
	  };

/**
 * Answers an upgrade that arrives or waits when the module server closes.
 * Vite's client does not open a refused hot update connection again: it
 * reports that it failed to connect. Its ping, which also arrives as an
 * upgrade, tries again every second.
 */
function refuseUpgrade(socket: Duplex): void {
	socket.end(
		"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
	);
}

function testReconnectRequest(request: IncomingMessage): boolean {
	return request.url?.split("?", 1)[0] === DEV_RECONNECT_PATHNAME;
}

/** Ends the answer to an import of the reconnect module with the module that carries `outcome`. */
function endReconnectModule(
	response: ServerResponse,
	outcome: DevUpdateOutcome,
): void {
	if (!response.destroyed) {
		response.end(`export const outcome = ${JSON.stringify(outcome)};\n`);
	}
}

/**
 * Hosts only Vite middleware and its WebSocket; the application has its own
 * server. `holdRequests` keeps every request that arrives, except the imports
 * of the reconnect module, from reaching Vite until `endUpdate`, which passes
 * them to Vite in their order.
 *
 * Vite registers its WebSocket server's `upgrade` listener on this server
 * through `EventEmitter` methods (`on`, `addListener`, `once`) and removes it
 * with `off` or `removeListener`. The module server keeps those listeners out
 * of its own event dispatch: its one `upgrade` listener hands each upgrade to
 * the listener of the Vite server that is active when the upgrade arrives,
 * also while it holds requests, so the WebSocket server of a Vite server that
 * a failed restart created never receives a connection.
 * `activateUpgradeCandidate` makes the latest registered listener the active
 * one. A hot update connection that arrives while no Vite server is active
 * waits for the next activation. Vorma refuses Vite's reload ping until the
 * reconnect module can report a successful update.
 *
 * The module server also answers the imports of the reconnect module, through
 * which a browser that lost its connection to Vite learns the outcome of each
 * update (see `DEV_RECONNECT_PATHNAME` for the protocol). It passes these
 * requests to Vite also while it holds requests, so that Vite's CORS and host
 * checks run first. Vorma's Vite plugin then calls `answerReconnect`. When
 * an update completes or fails, `endUpdate` answers waiting imports with its
 * outcome. If server work interrupts the update, the imports keep waiting.
 */
export function createDevModuleServer(address: DevModuleServerAddress) {
	return Effect.gen(function* () {
		let handling:
			| { readonly kind: "unavailable" }
			| { readonly kind: "serving"; readonly handler: RequestListener }
			| {
					readonly kind: "holding";
					readonly handler: RequestListener;
					readonly held: ReturnType<
						typeof createHeldConnections<HeldRequest>
					>;
			  }
			| { readonly kind: "closed" } = { kind: "unavailable" };
		let upgradeListeners: UpgradeListeners<UpgradeListener> = {
			kind: "none",
		};
		const heldUpgrades = createHeldConnections<HeldUpgrade>();
		let reconnects: ReconnectImports = {
			kind: "waiting",
			responses: createHeldConnections(),
		};
		function dispatchUpgrade(
			request: IncomingMessage,
			socket: Duplex,
			head: Buffer,
		) {
			// Node's HTTP server leaves an upgraded socket without an error
			// listener, and a client can reset the connection at any time.
			socket.on("error", () => undefined);
			// Vite reloads the document as soon as its ping opens. The next
			// application process may still be starting on a separate port.
			if (
				handling.kind === "closed" ||
				(reconnects.kind === "waiting" &&
					request.headers["sec-websocket-protocol"] === "vite-ping")
			) {
				refuseUpgrade(socket);
				return;
			}
			const listeners = upgradeListeners;
			if (
				listeners.kind === "active" ||
				listeners.kind === "active-and-candidate"
			) {
				listeners.active(request, socket, head);
				return;
			}
			heldUpgrades.add({ request, socket, head }, socket);
		}
		const server = yield* Effect.acquireRelease(
			Effect.sync(() => {
				const created = createServer((request, response) => {
					if (
						handling.kind === "serving" ||
						(handling.kind === "holding" &&
							testReconnectRequest(request))
					) {
						handling.handler(request, response);
					} else if (handling.kind === "holding") {
						handling.held.add({ request, response }, response);
					} else {
						response.writeHead(503).end();
					}
				});
				created.on("upgrade", dispatchUpgrade);
				const addServerListener = created.on.bind(created);
				const addServerListenerAlias =
					created.addListener.bind(created);
				const addServerOnceListener = created.once.bind(created);
				const removeServerListener = created.off.bind(created);
				const removeServerListenerAlias =
					created.removeListener.bind(created);
				const onceUpgradeWrappers = new WeakMap<
					UpgradeListener,
					UpgradeListener
				>();
				function registerUpgrade(listener: EventListener) {
					upgradeListeners = registerUpgradeListener(
						upgradeListeners,
						listener as UpgradeListener,
					);
					return created;
				}
				function forgetUpgrade(listener: EventListener) {
					const upgradeListener = listener as UpgradeListener;
					const wrapped = onceUpgradeWrappers.get(upgradeListener);
					if (wrapped !== undefined) {
						onceUpgradeWrappers.delete(upgradeListener);
						upgradeListeners = forgetUpgradeListener(
							upgradeListeners,
							wrapped,
						);
					}
					upgradeListeners = forgetUpgradeListener(
						upgradeListeners,
						upgradeListener,
					);
					return created;
				}
				// Intercept every EventEmitter registration and removal method for
				// `upgrade` so that Vite's WebSocket server listeners always pass through
				// Vorma's active-server upgrade gating; other events keep their own dispatch.
				return Object.assign(created, {
					on(event: string | symbol, listener: EventListener) {
						return event === "upgrade"
							? registerUpgrade(listener)
							: addServerListener(event, listener);
					},
					addListener(
						event: string | symbol,
						listener: EventListener,
					) {
						return event === "upgrade"
							? registerUpgrade(listener)
							: addServerListenerAlias(event, listener);
					},
					once(event: string | symbol, listener: EventListener) {
						if (event !== "upgrade") {
							return addServerOnceListener(event, listener);
						}
						const upgradeListener = listener as UpgradeListener;
						function onceWrapper(
							request: IncomingMessage,
							socket: Duplex,
							head: Buffer,
						) {
							upgradeListeners = forgetUpgradeListener(
								upgradeListeners,
								onceWrapper,
							);
							onceUpgradeWrappers.delete(upgradeListener);
							upgradeListener(request, socket, head);
						}
						onceUpgradeWrappers.set(upgradeListener, onceWrapper);
						upgradeListeners = registerUpgradeListener(
							upgradeListeners,
							onceWrapper,
						);
						return created;
					},
					off(event: string | symbol, listener: EventListener) {
						return event === "upgrade"
							? forgetUpgrade(listener)
							: removeServerListener(event, listener);
					},
					removeListener(
						event: string | symbol,
						listener: EventListener,
					) {
						return event === "upgrade"
							? forgetUpgrade(listener)
							: removeServerListenerAlias(event, listener);
					},
				});
			}),
			(server) => {
				return Effect.callback<void>((resume) => {
					const previous = handling;
					handling = { kind: "closed" };
					if (previous.kind === "holding") {
						for (const held of previous.held.takeAll()) {
							held.response.writeHead(503).end();
						}
					}
					for (const held of heldUpgrades.takeAll()) {
						refuseUpgrade(held.socket);
					}
					const previousReconnects = reconnects;
					reconnects = {
						kind: "waiting",
						responses: createHeldConnections(),
					};
					if (previousReconnects.kind === "waiting") {
						// The headers left already, so the import fails only when
						// the connection ends.
						for (const response of previousReconnects.responses.takeAll()) {
							response.destroy();
						}
					}
					server.close(() => resume(Effect.void));
					server.closeAllConnections();
				});
			},
		);
		const listen = Effect.callback<void, DevModuleServerIssue>((resume) => {
			function failListen(cause: unknown) {
				resume(
					Effect.fail({
						_tag: "DevModuleServerIssue",
						port: address.port,
						msg: `Vorma could not listen on ${MODULE_SERVER_HOST}:${address.port} for its module server: ${describeCause(cause)}. Vorma reserves another port and starts Vite again.`,
						cause,
					}),
				);
			}
			server.once("error", failListen);
			server.listen(address.port, MODULE_SERVER_HOST, () => {
				server.off("error", failListen);
				resume(Effect.void);
			});
		});
		/** Makes the imports of the reconnect module wait for the end of the next update. */
		function holdReconnects() {
			if (reconnects.kind === "answering") {
				reconnects = {
					kind: "waiting",
					responses: createHeldConnections(),
				};
			}
		}
		return {
			server,
			listen,
			origin: address.origin,
			webSocketOrigin: address.webSocketOrigin,
			port: address.port,
			setHandler(next: RequestListener) {
				if (handling.kind === "unavailable") {
					handling = { kind: "serving", handler: next };
				}
			},
			/**
			 * Makes the latest registered Vite server's `upgrade` listener the one
			 * that receives WebSocket upgrades, and hands it the upgrades that
			 * arrived while no listener was active.
			 */
			activateUpgradeCandidate() {
				upgradeListeners = activateUpgradeListener(upgradeListeners);
				if (upgradeListeners.kind === "active") {
					const { active } = upgradeListeners;
					for (const held of heldUpgrades.takeAll()) {
						active(held.request, held.socket, held.head);
					}
				}
			},
			/** Holds requests for Vorma's restart of Vite, and makes the imports of the reconnect module wait. */
			holdRequests() {
				if (handling.kind === "serving") {
					handling = {
						kind: "holding",
						handler: handling.handler,
						held: createHeldConnections(),
					};
				}
				holdReconnects();
			},
			/** Makes reconnect imports wait and refuses reload pings until an update completes. */
			holdReconnects,
			/** Whether a browser waits for the outcome of an update. */
			testReconnectsWaiting(): boolean {
				return (
					reconnects.kind === "waiting" &&
					reconnects.responses.testWaiting()
				);
			},
			/**
			 * Answers an import of the reconnect module that passed Vite's CORS
			 * and host checks. The headers leave at once; the module follows now
			 * or when the next update ends.
			 */
			answerReconnect(response: ServerResponse) {
				if (handling.kind === "closed") {
					response.writeHead(503).end();
					return;
				}
				response.writeHead(200, {
					"content-type": "text/javascript",
					"cache-control": "no-store",
				});
				response.flushHeaders();
				if (reconnects.kind === "answering") {
					endReconnectModule(response, { kind: "completed" });
					return;
				}
				reconnects.responses.add(response, response);
			},
			/**
			 * Ends an update that completed or failed: passes the held requests
			 * to Vite in their order, and answers the imports of the reconnect
			 * module that wait with `outcome`. After a failed update, later
			 * imports wait for the next update.
			 */
			endUpdate(outcome: DevUpdateOutcome) {
				if (handling.kind === "closed") {
					return;
				}
				if (handling.kind === "holding") {
					const { handler, held } = handling;
					handling = { kind: "serving", handler };
					for (const item of held.takeAll()) {
						handler(item.request, item.response);
					}
				}
				const waiting =
					reconnects.kind === "waiting"
						? reconnects.responses.takeAll()
						: [];
				reconnects =
					outcome.kind === "completed"
						? { kind: "answering" }
						: {
								kind: "waiting",
								responses: createHeldConnections(),
							};
				for (const response of waiting) {
					endReconnectModule(response, outcome);
				}
			},
		};
	});
}
