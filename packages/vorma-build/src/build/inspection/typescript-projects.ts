import type { Readable } from "node:stream";
import { fileURLToPath } from "node:url";
import { NodeStream } from "@effect/platform-node-shared";
import { Effect, Stream } from "effect";
import { spawnSupervisedChildProcess } from "primitives-ts/processes/child-processes/node";
import { callWithResult } from "primitives-ts/results";
import {
	BUILD_PROCESS_SHUTDOWN_GRACE_MILLIS,
	readInheritedEnvironment,
} from "../process.js";
import type { ClientInspection, InspectionIssues } from "./inspect-projects.js";
import type { TsWorkerRequest, TsWorkerResponse } from "./typescript-worker.js";

/*
The build's reader of client source. Each query runs `typescript/unstable/sync`
inside a disposable Node worker process supervised in its own process group.
Running synchronously inside a child process keeps the parent event loop free
for parallel Rust server builds, stops the worker and `tsgo` together on parent
cancellation, and reports compiler exit immediately without private monkey
patches.
*/

export type TsProjectIssue = {
	readonly _tag: "TsProjectIssue";
	readonly msg: string;
	readonly cause?: unknown;
};

export type ClientInspectionOutput = {
	readonly inspection: ClientInspection;
	readonly sourceFileNames: ReadonlyArray<string>;
	readonly rootFiles: ReadonlyArray<string>;
	readonly fsFiles: ReadonlySet<string>;
	readonly fsDirs: ReadonlySet<string>;
};

function createTsProjectIssue(msg: string, cause?: unknown): TsProjectIssue {
	return cause === undefined
		? { _tag: "TsProjectIssue", msg }
		: { _tag: "TsProjectIssue", msg, cause };
}

function getWorkerScriptPath(): string {
	const workerFileName = import.meta.url.endsWith(".ts")
		? "./typescript-worker.ts"
		: "./typescript-worker.js";
	return fileURLToPath(new URL(workerFileName, import.meta.url));
}

function readStreamText(stream: Readable | null) {
	if (stream === null) {
		return Effect.succeed("");
	}
	return Stream.mkString(
		Stream.decodeText(
			NodeStream.fromReadable({
				evaluate: () => stream,
				onError: (error) => {
					return createTsProjectIssue(
						`Vorma could not read output from the TypeScript worker process: ${String(error)}`,
						error,
					);
				},
			}),
		),
	);
}

function parseWorkerResponse(text: string): TsWorkerResponse | undefined {
	const trimmed = text.trim();
	if (trimmed.length === 0) {
		return undefined;
	}
	const parsed = callWithResult(() => JSON.parse(trimmed) as unknown);
	if (
		parsed.kind === "error" ||
		typeof parsed.value !== "object" ||
		parsed.value === null ||
		!("kind" in parsed.value) ||
		typeof parsed.value.kind !== "string"
	) {
		return undefined;
	}
	return parsed.value as TsWorkerResponse;
}

function runTsWorker(
	request: TsWorkerRequest,
): Effect.Effect<TsWorkerResponse, TsProjectIssue> {
	return Effect.scoped(
		Effect.gen(function* () {
			const child = yield* Effect.acquireRelease(
				Effect.promise(() => {
					return spawnSupervisedChildProcess({
						cmd: [process.execPath, getWorkerScriptPath()],
						cwd: request.configDir,
						env: readInheritedEnvironment(),
						stdin: "pipe",
						stdout: "pipe",
						stderr: "pipe",
						shutdownGraceMillis:
							BUILD_PROCESS_SHUTDOWN_GRACE_MILLIS,
					});
				}).pipe(
					Effect.flatMap((result) => {
						return result.kind === "ok"
							? Effect.succeed(result.value)
							: Effect.fail(
									createTsProjectIssue(
										`Vorma could not start the TypeScript worker process: ${result.error.msg}`,
										result.error.cause,
									),
								);
					}),
				),
				(supervised) => Effect.promise(() => supervised.terminate()),
			);
			const payload = JSON.stringify(request);
			if (child.stdin === null) {
				return yield* Effect.fail(
					createTsProjectIssue(
						"Vorma could not write to the TypeScript worker process because standard input was unavailable",
					),
				);
			}
			// Swallow broken-pipe stream errors so an early worker exit surfaces
			// cleanly through `child.exit` rather than as an uncaught stream error.
			child.stdin.on("error", () => {});
			child.stdin.end(payload);

			const [stdoutText, stderrText, exitResult] = yield* Effect.all(
				[
					readStreamText(child.stdout),
					readStreamText(child.stderr),
					Effect.promise(() => child.exit),
				],
				{ concurrency: "unbounded" },
			);

			if (exitResult.kind === "error") {
				return yield* Effect.fail(
					createTsProjectIssue(
						`Vorma could not supervise the TypeScript worker process: ${exitResult.error.msg}`,
						exitResult.error.cause,
					),
				);
			}
			const parsed = parseWorkerResponse(stdoutText);
			const exit = exitResult.value;
			if (exit.signal !== null || exit.code !== 0) {
				if (parsed?.kind === "ts-project-issue") {
					return yield* Effect.fail(createTsProjectIssue(parsed.msg));
				}
				const details = stderrText.trim();
				const reason =
					exit.signal !== null
						? `signal ${exit.signal}`
						: `code ${exit.code}`;
				return yield* Effect.fail(
					createTsProjectIssue(
						`Vorma could not read the application's client TypeScript project: the worker process ended with ${reason}${details.length > 0 ? `: ${details}` : ""}`,
					),
				);
			}
			if (parsed === undefined) {
				const details = stderrText.trim();
				return yield* Effect.fail(
					createTsProjectIssue(
						`Vorma received an invalid response from the TypeScript worker process${details.length > 0 ? `: ${details}` : ""}`,
					),
				);
			}
			return parsed;
		}),
	);
}

/** Reads the client project's root files without loading its program or declaration types. */
export function readClientProjectRoots(input: {
	readonly configDir: string;
	readonly clientTsConfigFilePath: string;
}): Effect.Effect<ReadonlyArray<string>, TsProjectIssue> {
	return runTsWorker({
		kind: "read-roots",
		configDir: input.configDir,
		clientTsConfigFilePath: input.clientTsConfigFilePath,
	}).pipe(
		Effect.flatMap((response) => {
			if (response.kind === "roots") {
				return Effect.succeed(response.fileNames);
			}
			if (response.kind === "ts-project-issue") {
				return Effect.fail(createTsProjectIssue(response.msg));
			}
			return Effect.fail(
				createTsProjectIssue(
					`Vorma received an unexpected TypeScript worker response kind: ${response.kind}`,
				),
			);
		}),
	);
}

/** Runs full client project inspection inside a disposable TypeScript sync worker. */
export function inspectClientProjectInWorker(input: {
	readonly configDir: string;
	readonly clientTsConfigFilePath: string;
	readonly clientTypesFilePath: string;
	readonly viewFilePattern: string;
	readonly fileOverrides: Readonly<Record<string, string>>;
	readonly recordFsInputs: boolean;
}): Effect.Effect<ClientInspectionOutput, InspectionIssues | TsProjectIssue> {
	return Effect.gen(function* () {
		const response = yield* runTsWorker({
			kind: "inspect-client",
			configDir: input.configDir,
			clientTsConfigFilePath: input.clientTsConfigFilePath,
			clientTypesFilePath: input.clientTypesFilePath,
			viewFilePattern: input.viewFilePattern,
			fileOverrides: input.fileOverrides,
			recordFsInputs: input.recordFsInputs,
		});
		if (response.kind === "client-inspection") {
			return {
				inspection: {
					clientViews: response.views,
					staticPublicAssetLookups: response.staticPublicAssetLookups,
					clientSourceTexts: new Map(response.sourceTexts),
					inspectedClientFiles: new Set(
						response.inspectedClientFiles,
					),
				},
				sourceFileNames: response.sourceFileNames,
				rootFiles: response.rootFiles,
				fsFiles: new Set(response.fsFiles),
				fsDirs: new Set(response.fsDirs),
			} satisfies ClientInspectionOutput;
		}
		if (response.kind === "inspection-issues") {
			return yield* Effect.fail({
				_tag: "InspectionIssues",
				issues: response.issues,
			} satisfies InspectionIssues);
		}
		if (response.kind === "ts-project-issue") {
			return yield* Effect.fail(createTsProjectIssue(response.msg));
		}
		return yield* Effect.fail(
			createTsProjectIssue(
				`Vorma received an unexpected TypeScript worker response kind: ${response.kind}`,
			),
		);
	});
}
