import {
	type FSWatcher,
	existsSync,
	lstatSync,
	watch as watchFs,
} from "node:fs";
import { lstat, readdir } from "node:fs/promises";
import * as nodePath from "node:path";
import { watch } from "chokidar";
import { Effect, Equal, Result, ScopedRef } from "effect";
import { testAtomicWriteTemporaryFileName } from "primitives-ts/fs/atomic-writes/node";
import { testPathContained } from "primitives-ts/fs/path-containment/node";
import { normalizePath } from "vite";
import { describeCause } from "../issues.js";
import { createDevChanges } from "./changes.js";

/** The native watcher could not start. */
export type DevWatchIssue = {
	readonly _tag: "DevWatchIssue";
	readonly msg: string;
	readonly cause: unknown;
};

const IGNORED_DIR_NAMES = new Set(["node_modules", "target", ".git"]);

// Chokidar v5 throttles repeated `change` events on one path for 50 ms. A
// trailing stat check after that window detects rapid follow-up writes without
// delaying the initial event.
const CHOKIDAR_RECHECK_DELAY_MILLIS = 65;

function readFileSignatureSync(filePath: string): string {
	const stat = Result.try(() =>
		lstatSync(filePath, { bigint: true, throwIfNoEntry: false }),
	);
	if (Result.isFailure(stat) || stat.success === undefined) {
		return "missing";
	}
	return `${stat.success.ino}:${stat.success.size}:${stat.success.mtimeNs}:${stat.success.ctimeNs}`;
}

function readFileSignature(filePath: string): Promise<string> {
	return lstat(filePath, { bigint: true }).then(
		(stat) => `${stat.ino}:${stat.size}:${stat.mtimeNs}:${stat.ctimeNs}`,
		() => "missing",
	);
}

function readDirIdentitySync(dirPath: string): string {
	const stat = Result.try(() =>
		lstatSync(dirPath, { bigint: true, throwIfNoEntry: false }),
	);
	if (
		Result.isFailure(stat) ||
		stat.success === undefined ||
		!stat.success.isDirectory()
	) {
		return "missing";
	}
	return `${stat.success.dev}:${stat.success.ino}`;
}

/**
 * Whether a path is inside a directory named `node_modules`, `target`, or
 * `.git` at any level below the configuration directory. Vorma's watcher and
 * Vite's watcher both ignore these paths. Directories above the configuration
 * directory do not count, so a project inside a directory with one of these
 * names is still watched.
 */
export function testIgnoredDirPath(input: {
	readonly configDir: string;
	readonly filePath: string;
}) {
	return nodePath
		.relative(input.configDir, input.filePath)
		.split(/[/\\]/)
		.some((segment) => IGNORED_DIR_NAMES.has(segment));
}

/** Whether a path is a temporary file through which Vorma atomically writes a file beside a generated path. */
function testTemporaryOutputPath(input: {
	readonly generatedPath: string;
	readonly filePath: string;
}) {
	return (
		nodePath.dirname(input.filePath) ===
			nodePath.dirname(input.generatedPath) &&
		testAtomicWriteTemporaryFileName(nodePath.basename(input.filePath))
	);
}

/** Application watching survives Vite restarts and failed replacement builds. */
export function createDevWatcher(input: {
	readonly configFilePath: string;
	readonly generatedPaths: ReadonlyArray<string>;
}) {
	return Effect.gen(function* () {
		const changes = yield* createDevChanges();
		type WatchPlan = {
			readonly paths: ReadonlyArray<string>;
			readonly generatedPaths: ReadonlyArray<string>;
		};
		const configDir = nodePath.dirname(input.configFilePath);
		function testIgnoredPath(filePath: string) {
			return testIgnoredDirPath({ configDir, filePath });
		}
		function acquireWatcher(plan: WatchPlan) {
			return Effect.gen(function* () {
				type WatcherSessionState =
					| {
							readonly kind: "open";
							readonly recheckTimers: Map<
								string,
								ReturnType<typeof setTimeout>
							>;
					  }
					| { readonly kind: "closed" };
				let sessionState: WatcherSessionState = {
					kind: "open",
					recheckTimers: new Map(),
				};
				function testExcludedPath(filePath: string) {
					return (
						testIgnoredPath(filePath) ||
						plan.generatedPaths.some((generatedPath) => {
							return (
								testPathContained({
									path: nodePath,
									dir: generatedPath,
									filePath,
								}) ||
								testTemporaryOutputPath({
									generatedPath,
									filePath,
								})
							);
						})
					);
				}
				async function recordPresentFiles(
					dirPath: string,
				): Promise<void> {
					const entries = await readdir(dirPath, {
						withFileTypes: true,
					}).catch(() => undefined);
					if (
						entries === undefined ||
						sessionState.kind === "closed"
					) {
						return;
					}
					for (const entry of entries) {
						const entryPath = nodePath.posix.join(
							dirPath,
							entry.name,
						);
						if (testExcludedPath(entryPath)) {
							continue;
						}
						if (entry.isDirectory()) {
							await recordPresentFiles(entryPath);
						} else if (entry.isFile()) {
							changes.recordChange(entryPath);
						}
					}
				}
				type RootHandle = {
					readonly dispose: () => Promise<void>;
				};
				type StartupState =
					| {
							readonly kind: "pending";
							readonly deferred: PromiseWithResolvers<void>;
					  }
					| { readonly kind: "settled" };
				type ParentWatchState =
					| { readonly kind: "inactive" }
					| {
							readonly kind: "watching";
							readonly watcher: FSWatcher;
					  };
				type RootMountState =
					| {
							readonly kind: "mounted";
							readonly handle: RootHandle;
							readonly generation: number;
							readonly identity: string;
							readonly startup: StartupState;
					  }
					| {
							readonly kind: "closing-for-remount";
							readonly closing: Promise<void>;
							readonly generation: number;
							readonly identity: string;
							readonly startup: StartupState;
					  }
					| {
							readonly kind: "waiting-for-root";
							readonly generation: number;
							readonly startup: StartupState;
					  }
					| {
							readonly kind: "closed";
							readonly closing: Promise<void>;
					  };
				function mountRoot(root: string) {
					const parentDir = nodePath.posix.dirname(root);
					const rootBase = nodePath.posix.basename(root);
					const startupDeferred = Promise.withResolvers<void>();
					let parentWatch: ParentWatchState = { kind: "inactive" };

					function startWatcher(input: {
						readonly initialStartup: boolean;
						readonly generation: number;
					}): RootHandle {
						let handleState:
							| { readonly kind: "open" }
							| { readonly kind: "disposed" } = { kind: "open" };
						const rootWatcher = watch(root, {
							atomic: false,
							ignoreInitial: true,
							ignored: testExcludedPath,
						});
						function dispose() {
							handleState = { kind: "disposed" };
							return rootWatcher.close();
						}
						rootWatcher.on("all", (event, filePath) => {
							if (
								handleState.kind === "disposed" ||
								sessionState.kind === "closed"
							) {
								return;
							}
							const { recheckTimers } = sessionState;
							const baseline = readFileSignatureSync(filePath);
							changes.recordChange(filePath);
							const file = normalizePath(filePath);
							const existingTimer = recheckTimers.get(file);
							if (existingTimer !== undefined) {
								clearTimeout(existingTimer);
								recheckTimers.delete(file);
							}
							if (
								(event === "add" || event === "change") &&
								baseline !== "missing"
							) {
								const timer = setTimeout(() => {
									if (sessionState.kind === "open") {
										sessionState.recheckTimers.delete(file);
									}
									if (
										handleState.kind === "disposed" ||
										sessionState.kind === "closed"
									) {
										return;
									}
									void readFileSignature(filePath).then(
										(current) => {
											if (
												handleState.kind === "open" &&
												sessionState.kind === "open" &&
												current !== "missing" &&
												current !== baseline
											) {
												changes.recordChange(filePath);
											}
										},
									);
								}, CHOKIDAR_RECHECK_DELAY_MILLIS);
								recheckTimers.set(file, timer);
							}
							if (event === "unlinkDir" && file === root) {
								syncRootState(true);
							} else if (
								(event === "unlinkDir" || event === "unlink") &&
								!existsSync(root)
							) {
								syncRootState(false);
							}
						});
						rootWatcher.once("ready", () => {
							if (
								handleState.kind === "disposed" ||
								sessionState.kind === "closed" ||
								rootState.kind !== "mounted"
							) {
								return;
							}
							if (
								input.generation !== rootState.generation &&
								rootState.identity !== "missing"
							) {
								return;
							}
							if (rootState.startup.kind === "pending") {
								rootState.startup.deferred.resolve();
								rootState = {
									...rootState,
									startup: { kind: "settled" },
								};
							}
							if (!input.initialStartup) {
								changes.recordChange(root);
								void recordPresentFiles(root);
							}
						});
						rootWatcher.on("error", (cause) => {
							if (
								handleState.kind === "disposed" ||
								sessionState.kind === "closed" ||
								rootState.kind !== "mounted" ||
								input.generation !== rootState.generation
							) {
								return;
							}
							if (rootState.startup.kind === "pending") {
								rootState.startup.deferred.reject(cause);
							} else {
								changes.recordError(cause);
							}
						});
						return { dispose };
					}

					let rootState: RootMountState = {
						kind: "mounted",
						handle: startWatcher({
							initialStartup: true,
							generation: 0,
						}),
						generation: 0,
						identity: readDirIdentitySync(root),
						startup: {
							kind: "pending",
							deferred: startupDeferred,
						},
					};

					async function finishRemount(input: {
						readonly generation: number;
						readonly closing: Promise<void>;
					}) {
						// Wait for the previous Chokidar instance to close so that it clears
						// Chokidar's shared FsWatchInstances entry before creating the new
						// watcher on the replacement directory inode.
						await input.closing;
						if (
							sessionState.kind === "closed" ||
							rootState.kind !== "closing-for-remount" ||
							rootState.generation !== input.generation
						) {
							return;
						}
						const currentIdentity = readDirIdentitySync(root);
						if (currentIdentity === "missing") {
							rootState = {
								kind: "waiting-for-root",
								generation: input.generation,
								startup: rootState.startup,
							};
							return;
						}
						rootState = {
							kind: "mounted",
							handle: startWatcher({
								initialStartup: false,
								generation: input.generation,
							}),
							generation: input.generation,
							identity: currentIdentity,
							startup: rootState.startup,
						};
					}

					function syncRootState(chokidarUnlinkedRoot: boolean) {
						if (
							sessionState.kind === "closed" ||
							rootState.kind === "closed"
						) {
							return;
						}
						const nextIdentity = readDirIdentitySync(root);
						const previousIdentity =
							rootState.kind === "waiting-for-root"
								? "missing"
								: rootState.identity;
						const identityChanged =
							nextIdentity !== previousIdentity;
						if (nextIdentity === "missing") {
							// Keep the active Chokidar instance open until `root` returns so that
							// pending child removal events still finish arriving.
							if (identityChanged) {
								let nextStartup = rootState.startup;
								if (
									parentWatch.kind === "watching" &&
									nextStartup.kind === "pending"
								) {
									nextStartup.deferred.resolve();
									nextStartup = { kind: "settled" };
								}
								if (rootState.kind === "mounted") {
									rootState = {
										...rootState,
										generation: rootState.generation + 1,
										identity: "missing",
										startup: nextStartup,
									};
								} else if (
									rootState.kind === "closing-for-remount"
								) {
									rootState = {
										...rootState,
										generation: rootState.generation + 1,
										identity: "missing",
										startup: nextStartup,
									};
								}
							}
							return;
						}
						if (!identityChanged && !chokidarUnlinkedRoot) {
							return;
						}
						const nextGeneration = rootState.generation + 1;
						const closing =
							rootState.kind === "mounted"
								? rootState.handle.dispose()
								: rootState.kind === "closing-for-remount"
									? rootState.closing
									: Promise.resolve();
						rootState = {
							kind: "closing-for-remount",
							closing,
							generation: nextGeneration,
							identity: nextIdentity,
							startup: rootState.startup,
						};
						void finishRemount({
							generation: nextGeneration,
							closing,
						});
					}

					// Watch the parent directory with `node:fs` because removing a watched
					// root directory does not reliably make Chokidar report its deletion or
					// its later re-creation.
					if (parentDir !== root && existsSync(parentDir)) {
						const parent = Result.try(() => {
							return watchFs(
								parentDir,
								{ persistent: false },
								(_eventType, fileName) => {
									if (
										fileName === null ||
										String(fileName) === rootBase
									) {
										syncRootState(false);
									}
								},
							);
						});
						if (Result.isSuccess(parent)) {
							parentWatch = {
								kind: "watching",
								watcher: parent.success,
							};
							parent.success.on("error", (cause) => {
								changes.recordError(cause);
								parent.success.close();
								parentWatch = { kind: "inactive" };
							});
						} else {
							changes.recordError(parent.failure);
						}
					}

					function close() {
						if (parentWatch.kind === "watching") {
							parentWatch.watcher.close();
							parentWatch = { kind: "inactive" };
						}
						const closing =
							rootState.kind === "mounted"
								? rootState.handle.dispose()
								: rootState.kind === "closing-for-remount" ||
									  rootState.kind === "closed"
									? rootState.closing
									: Promise.resolve();
						rootState = { kind: "closed", closing };
						return closing;
					}

					return {
						ready: startupDeferred.promise,
						close,
					};
				}

				const mountedRoots = yield* Effect.acquireRelease(
					Effect.sync(() => {
						return plan.paths.map((root) => mountRoot(root));
					}),
					(mounted) => {
						return Effect.promise(() => {
							if (sessionState.kind === "open") {
								for (const timer of sessionState.recheckTimers.values()) {
									clearTimeout(timer);
								}
								sessionState.recheckTimers.clear();
							}
							sessionState = { kind: "closed" };
							return Promise.all(
								mounted.map((item) => item.close()),
							).then(() => undefined);
						});
					},
				);
				yield* Effect.tryPromise({
					try: () => {
						return Promise.all(
							mountedRoots.map((mounted) => mounted.ready),
						);
					},
					catch: (cause): DevWatchIssue => {
						return {
							_tag: "DevWatchIssue",
							msg: `Vorma could not watch the application's files: ${describeCause(cause)}`,
							cause,
						};
					},
				});
				return plan;
			});
		}
		const reference = yield* ScopedRef.fromAcquire(
			acquireWatcher({
				paths: [normalizePath(configDir)],
				generatedPaths: input.generatedPaths,
			}),
		);
		return {
			...changes,
			watchPaths(next: WatchPlan) {
				return Effect.gen(function* () {
					const paths = [
						...new Set(
							[configDir, ...next.paths]
								.filter(
									(filePath) => !testIgnoredPath(filePath),
								)
								.map(normalizePath),
						),
					].sort();
					const plan: WatchPlan = {
						paths: paths.filter((filePath) => {
							return !paths.some((dir) => {
								return (
									dir !== filePath &&
									testPathContained({
										path: nodePath.posix,
										dir,
										filePath,
									})
								);
							});
						}),
						generatedPaths: [...next.generatedPaths].sort(),
					};
					if (!Equal.equals(yield* ScopedRef.get(reference), plan)) {
						yield* ScopedRef.set(reference, acquireWatcher(plan));
					}
				});
			},
		};
	});
}
