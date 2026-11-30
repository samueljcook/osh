import { Effect, Path } from "effect";
import { testPathContained } from "primitives-ts/fs/path-containment/node";
import { normalizePath } from "vite";
import { withApplicationInspection } from "../inspection/inspect-application.js";
import type { ClientInspection } from "../inspection/inspect-projects.js";
import {
	inspectCompiledRustServer,
	type CompiledRustServer,
} from "../inspection/rust-server.js";
import type { DevLayout } from "./generated-paths.js";
import { readServerSourceFiles } from "./server-sources.js";

export type DevSourceInputs = {
	/** The Rust server's inspection, which an inspection after a client-only change reuses. */
	readonly server: CompiledRustServer;
	/** The files that trigger a Rust server rebuild when they change. */
	readonly serverFiles: ReadonlySet<string>;
	readonly clientFiles: ReadonlySet<string>;
	readonly clientRootFiles: ReadonlySet<string>;
	/** Configuration and resolution inputs of the client project that are not program source files. */
	readonly resolutionFiles: ReadonlySet<string>;
	/** Native compiler directory enumeration, including configured inclusion scopes. */
	readonly dirs: ReadonlySet<string>;
};

/** What the client project contributes to development, as soon as the client's inspection exists. */
export type DevClientSources = {
	readonly inspection: ClientInspection;
	/** See `DevSourceInputs.resolutionFiles`. */
	readonly resolutionFiles: ReadonlySet<string>;
};

/** The files that the client compiler read and that are not program source files. */
function readResolutionFiles(input: {
	readonly fsFiles: ReadonlySet<string>;
	readonly clientFiles: ReadonlySet<string>;
}): ReadonlySet<string> {
	return new Set(
		[...input.fsFiles].filter((file) => !input.clientFiles.has(file)),
	);
}

/**
 * Inspects declarations and records the server's and the client compiler's
 * inputs without replacing filesystem behavior. `server` reuses the previous
 * inputs' server inspection when no server source changed, so the inspection
 * runs neither Cargo nor the server. `onClientSourcesFn` receives the client's
 * part while the server's inspection can still run.
 */
export function inspectDevSources<
	ClientE extends { readonly _tag: string; readonly msg: string },
	ClientR,
>(input: {
	readonly layout: DevLayout;
	readonly server:
		| { readonly _tag: "Inspect" }
		| {
				readonly _tag: "Reuse";
				readonly previous: DevSourceInputs;
		  };
	readonly onClientSourcesFn: (
		sources: DevClientSources,
	) => Effect.Effect<void, ClientE, ClientR>;
}) {
	const { layout } = input;
	return withApplicationInspection({
		layout,
		readServer:
			input.server._tag === "Reuse"
				? Effect.succeed(input.server.previous.server)
				: inspectCompiledRustServer({
						cargoManifestFilePath:
							layout.dev.server.cargoManifestFilePath,
						cargoBin: layout.dev.server.cargoBin,
						cargoArgs: layout.dev.server.cargoArgs,
						binArgs: layout.dev.server.binArgs,
						configDir: layout.configDir,
					}),
		recordFsInputs: true,
		onClientInspectedFn({ inspection, sourceFileNames, fsFiles }) {
			const clientFiles = new Set(sourceFileNames.map(normalizePath));
			return input.onClientSourcesFn({
				inspection,
				resolutionFiles: readResolutionFiles({ fsFiles, clientFiles }),
			});
		},
		useFn({ inspection, client, server }) {
			return Effect.gen(function* () {
				const clientFiles = new Set(
					client.sourceFileNames.map(normalizePath),
				);
				const serverFiles =
					input.server._tag === "Reuse"
						? input.server.previous.serverFiles
						: yield* readServerSourceFiles({
								executable: server.executable,
								cargoManifestFilePath:
									layout.dev.server.cargoManifestFilePath,
								cargo: layout.cargo,
							});
				const inputs: DevSourceInputs = {
					server,
					serverFiles,
					clientFiles,
					clientRootFiles: new Set(
						client.rootFiles.map(normalizePath),
					),
					resolutionFiles: readResolutionFiles({
						fsFiles: client.fsFiles,
						clientFiles,
					}),
					dirs: client.fsDirs,
				};
				return { inspection, inputs };
			});
		},
	});
}

/** Watches native compiler inputs while keeping generated writes out of the event stream. */
export function getDevSourceWatchPaths(input: {
	readonly layout: DevLayout;
	readonly sources: DevSourceInputs;
}) {
	return Effect.gen(function* () {
		const path = yield* Path.Path;
		const paths = new Set([
			...input.sources.serverFiles,
			...input.sources.clientFiles,
			...input.sources.clientRootFiles,
			...input.sources.resolutionFiles,
			...input.sources.dirs,
		]);
		return [...paths].filter((filePath) => {
			return !input.layout.generatedPaths.some((generatedPath) => {
				return testPathContained({
					path,
					dir: generatedPath,
					filePath,
				});
			});
		});
	});
}
