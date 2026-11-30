import type { EventEmitter } from "node:events";

type Connection = EventEmitter & { readonly destroyed: boolean };

/** Tracks live connections in arrival order until Vorma can answer them. */
export function createHeldConnections<T>() {
	const pending = new Map<
		T,
		{ readonly connection: Connection; readonly onClose: () => void }
	>();
	return {
		add(item: T, connection: Connection) {
			if (connection.destroyed) {
				return;
			}
			function onClose() {
				pending.delete(item);
			}
			pending.set(item, { connection, onClose });
			connection.once("close", onClose);
		},
		testWaiting() {
			for (const { connection } of pending.values()) {
				if (!connection.destroyed) {
					return true;
				}
			}
			return false;
		},
		takeAll() {
			const live: Array<T> = [];
			for (const [item, { connection, onClose }] of pending) {
				connection.off("close", onClose);
				if (!connection.destroyed) {
					live.push(item);
				}
			}
			pending.clear();
			return live;
		},
	};
}
