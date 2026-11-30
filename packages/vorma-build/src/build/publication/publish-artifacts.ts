import { Effect } from "effect";
import * as FileSystem from "effect/FileSystem";
import * as Path from "effect/Path";
import { encodeUtf8 } from "primitives-ts/encoding/utf8";
import { writeFileAtomically } from "primitives-ts/fs/atomic-writes/node";
import { stringifyJsonStable } from "primitives-ts/serialization/json";
import type { ApplicationSourceLayout } from "../config/source-layout.js";
import type { ApplicationGeneration } from "../generation/generate-application.js";
import { encodeContentHash, hashFile } from "../output/content-hash.js";
import { describeAtomicWriteError } from "../output/output-files.js";
import {
	checkOutputPath,
	type WrittenBuildMetadata,
} from "../output/output-ownership.js";
import type { ApplicationArtifacts } from "./assemble-artifacts.js";

export type ArtifactPublicationIssue = {
	readonly _tag: "ArtifactPublicationIssue";
	readonly msg: string;
	readonly cause: unknown;
};

/** Empties the public directory of `vorma dev` before a session adds its files. */
export function preparePublicOutput(
	sourceLayout: Pick<ApplicationSourceLayout, "publicDir" | "buildDir">,
) {
	return Effect.gen(function* () {
		const fileSystem = yield* FileSystem.FileSystem;
		const dir = sourceLayout.publicDir;
		yield* checkOutputPath({
			filePath: dir,
			rootDir: sourceLayout.buildDir,
		});
		yield* fileSystem.remove(dir, { force: true, recursive: true }).pipe(
			Effect.andThen(fileSystem.makeDirectory(dir, { recursive: true })),
			Effect.mapError((cause): ArtifactPublicationIssue => {
				return {
					_tag: "ArtifactPublicationIssue",
					msg: `Cannot prepare the public directory ${dir}: ${cause.message}`,
					cause,
				};
			}),
		);
	});
}

/**
 * Writes the build metadata, which the server reads, for the completed browser
 * build. The file is replaced atomically, because `vorma dev` writes it in the
 * build directory that its server reads.
 */
export function writeBuildMetadata(input: {
	readonly artifacts: ApplicationArtifacts;
	readonly generation: ApplicationGeneration;
}) {
	return Effect.gen(function* () {
		const path = yield* Path.Path;
		yield* Effect.forEach(
			input.artifacts.files,
			(file) => {
				return Effect.gen(function* () {
					const filePath = path.join(
						input.generation.sourceLayout.publicDir,
						file.fileName,
					);
					yield* checkOutputPath({
						filePath,
						rootDir: input.generation.sourceLayout.publicDir,
					}).pipe(
						Effect.mapError((cause): ArtifactPublicationIssue => {
							return {
								_tag: "ArtifactPublicationIssue",
								msg: cause.msg,
								cause,
							};
						}),
					);
					const actualHash = encodeContentHash(
						yield* hashFile(filePath),
					);
					if (actualHash !== file.hash) {
						return yield* Effect.fail({
							_tag: "ArtifactPublicationIssue",
							cause: undefined,
							msg: `Cannot publish ${file.fileName}: its written bytes differ from the build output. Plugins must finish content changes before the bundler calculates output hashes.`,
						} satisfies ArtifactPublicationIssue);
					}
				});
			},
			{ concurrency: 16, discard: true },
		);
		const metadataPath =
			input.generation.sourceLayout.buildMetadataFilePath;
		const serialized = stringifyJsonStable(input.artifacts.metadata, {
			format: { kind: "pretty", indent: "\t" },
		});
		if (serialized.kind === "error") {
			return yield* Effect.fail({
				_tag: "ArtifactPublicationIssue",
				msg: `Cannot write the build metadata ${metadataPath}: could not serialize metadata (${serialized.error.kind})`,
				cause:
					serialized.error.kind === "serialization-failed"
						? serialized.error.cause
						: serialized.error,
			} satisfies ArtifactPublicationIssue);
		}
		const encoded = encodeUtf8(`${serialized.value}\n`, {
			invalidText: "reject",
		});
		if (encoded.kind === "error") {
			return yield* Effect.fail({
				_tag: "ArtifactPublicationIssue",
				msg: `Cannot write the build metadata ${metadataPath}: serialized metadata contains an unpaired UTF-16 surrogate`,
				cause: encoded.error,
			} satisfies ArtifactPublicationIssue);
		}
		const written = yield* Effect.promise(() => {
			return writeFileAtomically({
				filePath: metadataPath,
				bytes: encoded.value,
				permissions: { kind: "platform-default" },
				replacement: "always",
				durability: "none",
			});
		});
		if (written.kind === "error") {
			return yield* Effect.fail({
				_tag: "ArtifactPublicationIssue",
				msg: `Cannot write the build metadata ${metadataPath}: ${describeAtomicWriteError(written.error)}`,
				cause: written.error,
			} satisfies ArtifactPublicationIssue);
		}
		return {
			_tag: "WrittenBuildMetadata",
			filePath: metadataPath,
			staticPublicAssetFileNames:
				input.artifacts.metadata.staticPublicAssetFileNames,
		} satisfies WrittenBuildMetadata;
	}).pipe(
		Effect.mapError((cause): ArtifactPublicationIssue => {
			if (cause._tag === "ArtifactPublicationIssue") {
				return cause;
			}
			return {
				_tag: "ArtifactPublicationIssue",
				msg: `Cannot write the build metadata ${input.generation.sourceLayout.buildMetadataFilePath}: ${cause.message}`,
				cause,
			};
		}),
	);
}
