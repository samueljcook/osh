import type { ServerBuildMetadata } from "../publication/assemble-artifacts.js";
import type { DevBrowserMsg } from "./browser-source.js";
import type { DevWork } from "./work.js";

type DocumentMetadata = Pick<
	ServerBuildMetadata,
	| "clientBuildId"
	| "criticalCss"
	| "devHeadHtml"
	| "devBodyPrependHtml"
	| "devBodyHtml"
>;

export function selectUpdateDelivery(input: {
	readonly work: DevWork;
	readonly restartsVite: boolean;
	readonly previous: DocumentMetadata;
	readonly next: DocumentMetadata;
}): {
	readonly inspection: "reload" | "hot-update";
	readonly messages: ReadonlyArray<DevBrowserMsg>;
} {
	const { work, previous, next } = input;
	if (input.restartsVite) {
		// A disconnected browser waits for publication through the reconnect module.
		return { inspection: "reload", messages: [] };
	}
	if (
		work.serverWork ||
		work.staticWork?.reloadsBrowser ||
		previous.clientBuildId !== next.clientBuildId ||
		previous.devHeadHtml !== next.devHeadHtml ||
		previous.devBodyPrependHtml !== next.devBodyPrependHtml ||
		previous.devBodyHtml !== next.devBodyHtml
	) {
		return { inspection: "reload", messages: [{ kind: "full-reload" }] };
	}
	const messages: Array<DevBrowserMsg> = [];
	if (previous.criticalCss !== next.criticalCss) {
		messages.push({ kind: "css", css: next.criticalCss });
	}
	messages.push({
		kind: work.staticWork?.revalidatesClientData ? "revalidate" : "ready",
	});
	return { inspection: "hot-update", messages };
}
