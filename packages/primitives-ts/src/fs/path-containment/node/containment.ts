import type nodePath from "node:path";
import { getErrorMsg } from "../../../error-msgs/index.ts";
import {
	callWithResultAsync,
	createErrorResult,
	createSuccessResult,
	type Result,
} from "../../../results/index.ts";
import { readErrorCode } from "../../node/file-metadata.ts";
import type {
	CanonicalPathError,
	PathContainmentError,
	PathContainmentOperations,
} from "./index.ts";
import { testPathContained } from "./index.ts";

export type ContainmentPathOperations = PathContainmentOperations &
	Pick<typeof nodePath, "basename" | "dirname" | "join" | "resolve">;

export type ContainmentEntryKind = "symbolic-link" | "directory" | "other";

export type ContainmentFileSystem = {
	readonly path: ContainmentPathOperations;
	readonly readEntryKind: (filePath: string) => Promise<ContainmentEntryKind>;
	readonly realpath: (filePath: string) => Promise<string>;
};

// POSIX resolves parent components after following the preceding symbolic links.
function toAbsolutePath(
	path: ContainmentPathOperations,
	filePath: string,
): string {
	if (path.sep !== "/") {
		return path.resolve(filePath);
	}
	return path.isAbsolute(filePath)
		? filePath
		: `${path.resolve(".")}/${filePath}`;
}

async function checkDirectory(
	fs: ContainmentFileSystem,
	path: string,
	allowMissing: boolean,
): Promise<Result<void, CanonicalPathError>> {
	const entry = await callWithResultAsync(() => fs.readEntryKind(path));
	if (entry.kind === "error") {
		return allowMissing && readErrorCode(entry.error) === "ENOENT"
			? createSuccessResult(undefined)
			: createErrorResult(toIoError({ path, cause: entry.error }));
	}
	return entry.value === "directory"
		? createSuccessResult(undefined)
		: createErrorResult(
				toIoError({
					path,
					cause: new Error(`${path} is not a directory`),
				}),
			);
}

export async function resolveCanonicalPathWithFs(input: {
	readonly filePath: string;
	readonly fs: ContainmentFileSystem;
}): Promise<Result<string, CanonicalPathError>> {
	const { fs } = input;
	let current = toAbsolutePath(fs.path, input.filePath);
	const missingComponents: Array<string> = [];
	let missingParent: CanonicalPathError | undefined;
	for (;;) {
		const resolved = await callWithResultAsync(() => fs.realpath(current));
		if (resolved.kind === "ok") {
			if (missingParent !== undefined) {
				return createErrorResult(missingParent);
			}
			if (missingComponents.length === 0) {
				return createSuccessResult(resolved.value);
			}
			const ancestor = await checkDirectory(fs, resolved.value, false);
			if (ancestor.kind === "error") {
				return ancestor;
			}
			return createSuccessResult(
				fs.path.join(resolved.value, ...missingComponents.reverse()),
			);
		}
		if (readErrorCode(resolved.error) !== "ENOENT") {
			return createErrorResult(
				toIoError({ path: current, cause: resolved.error }),
			);
		}
		// `realpath` fails with ENOENT both for a missing entry and for a
		// link to a missing target; only the first case continues upward.
		const entryPath =
			fs.path.sep === "/" ? current.replace(/\/+$/u, "") || "/" : current;
		const entry = await callWithResultAsync(() =>
			fs.readEntryKind(entryPath),
		);
		if (entry.kind === "ok") {
			if (entry.value !== "symbolic-link") {
				continue;
			}
			return createErrorResult({
				kind: "dangling-symbolic-link",
				linkPath: entryPath,
				msg: `${entryPath} is a symbolic link with a missing target`,
			});
		}
		if (readErrorCode(entry.error) !== "ENOENT") {
			return createErrorResult(
				toIoError({ path: current, cause: entry.error }),
			);
		}
		const parent = fs.path.dirname(current);
		if (parent === current) {
			return createErrorResult(
				toIoError({ path: current, cause: resolved.error }),
			);
		}
		const name = fs.path.basename(current);
		if (name === "..") {
			missingParent = toIoError({ path: current, cause: resolved.error });
		}
		missingComponents.push(name);
		current = parent;
	}
}

export async function checkPathContainedWithFs(input: {
	readonly dir: string;
	readonly filePath: string;
	readonly fs: ContainmentFileSystem;
}): Promise<Result<void, PathContainmentError>> {
	const { fs } = input;
	const dir = toAbsolutePath(fs.path, input.dir);
	const filePath = toAbsolutePath(fs.path, input.filePath);
	if (!testPathContained({ path: fs.path, dir, filePath })) {
		return createErrorResult({
			kind: "outside-dir",
			msg: `${filePath} is outside ${dir}`,
		});
	}
	const [canonicalDir, canonicalFilePath] = await Promise.all([
		resolveCanonicalPathWithFs({ filePath: dir, fs }),
		resolveCanonicalPathWithFs({ filePath, fs }),
	]);
	if (canonicalDir.kind === "error") {
		return canonicalDir;
	}
	if (canonicalFilePath.kind === "error") {
		return canonicalFilePath;
	}
	const directory = await checkDirectory(fs, canonicalDir.value, true);
	if (directory.kind === "error") {
		return directory;
	}
	const checked = await checkTraversedLinks({
		fs,
		dir,
		filePath,
		canonicalDir: canonicalDir.value,
	});
	if (checked.kind === "error") {
		return checked;
	}
	if (
		!testPathContained({
			path: fs.path,
			dir: canonicalDir.value,
			filePath: canonicalFilePath.value,
		})
	) {
		return createErrorResult({
			kind: "outside-dir",
			msg: `${canonicalFilePath.value} is outside ${canonicalDir.value}`,
		});
	}
	return createSuccessResult(undefined);
}

/** Checks every entry below the directory, including entries before a POSIX parent step. */
async function checkTraversedLinks(input: {
	fs: ContainmentFileSystem;
	dir: string;
	filePath: string;
	canonicalDir: string;
}): Promise<Result<void, PathContainmentError>> {
	const { fs, dir, filePath, canonicalDir } = input;
	const { path } = fs;
	const fromRoot =
		path.sep === "/" &&
		(dir.split("/").includes("..") || filePath.split("/").includes(".."));
	const parts = (fromRoot ? filePath : path.relative(dir, filePath))
		.split(path.sep)
		.filter((part) => part !== "" && part !== ".");
	let prefix = canonicalDir;
	let start = 0;
	if (fromRoot) {
		const base = dir
			.split("/")
			.filter((part) => part !== "" && part !== ".");
		while (start < base.length && base[start] === parts[start]) {
			start++;
		}
		prefix = "/" + parts.slice(0, start).join("/");
	}
	for (let index = start; index < parts.length; index++) {
		const part = parts[index]!;
		const parent = prefix;
		prefix = parent.endsWith(path.sep)
			? parent + part
			: parent + path.sep + part;
		if (part === "..") {
			continue;
		}
		const entry = await callWithResultAsync(() => fs.readEntryKind(prefix));
		if (entry.kind === "error") {
			if (readErrorCode(entry.error) === "ENOENT") {
				break;
			}
			return createErrorResult(
				toIoError({ path: prefix, cause: entry.error }),
			);
		}
		if (entry.value !== "symbolic-link") {
			continue;
		}
		if (fromRoot) {
			const physicalParent = await callWithResultAsync(() =>
				fs.realpath(parent),
			);
			if (physicalParent.kind === "error") {
				return createErrorResult(
					toIoError({ path: parent, cause: physicalParent.error }),
				);
			}
			if (
				!testPathContained({
					path,
					dir: canonicalDir,
					filePath: physicalParent.value,
				})
			) {
				continue;
			}
		}
		return createErrorResult({
			kind: "symbolic-link-below-dir",
			msg: `${prefix} is a symbolic link below ${canonicalDir}`,
		});
	}
	return createSuccessResult(undefined);
}

function toIoError(input: {
	readonly path: string;
	readonly cause: unknown;
}): CanonicalPathError {
	return {
		kind: "io",
		path: input.path,
		msg: `Cannot resolve ${input.path}: ${getErrorMsg(input.cause) ?? String(input.cause)}`,
		cause: input.cause,
	};
}
